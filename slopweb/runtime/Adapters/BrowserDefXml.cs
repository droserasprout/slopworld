// Core's private definition pass needs source identities for diagnostics and ordering.
// Parse each file's root into the final owner document so merging only reparents nodes.
using System.Runtime.CompilerServices;
using System.Xml;
using Verse;

namespace BrowserAdapters;

public static class BrowserDefXml
{
    [ThreadStatic]
    private static Batch? collecting;

    private sealed class Batch
    {
        public readonly XmlDocument Document = new();
        public readonly Dictionary<LoadableXmlAsset, XmlElement> Roots = new();
    }

    private static readonly ConditionalWeakTable<List<LoadableXmlAsset>, Batch> batches = new();

    public static List<LoadableXmlAsset> Collect(
        bool reload,
        Func<bool, List<LoadableXmlAsset>> load
    )
    {
        var previous = collecting;
        var batch = collecting = new();
        try
        {
            var assets = load(reload);
            batches.Add(assets, batch);
            return assets;
        }
        finally
        {
            collecting = previous;
        }
    }

    // Called inside the native constructor's try/catch with its configured reader.
    public static void Read(XmlDocument source, XmlReader reader, LoadableXmlAsset asset)
    {
        if (collecting is not { } batch)
        {
            source.Load(reader);
            return;
        }
        reader.MoveToContent();
        var root =
            batch.Document.ReadNode(reader) as XmlElement
            ?? throw new XmlException("Missing definition document element");
        // Consume trailing input before publishing any nodes from this source.
        while (!reader.EOF)
            reader.Read();
        NormalizeEmptyElements(root);
        batch.Roots.Add(asset, root);
    }

    // XmlDocument.ImportNode normalizes both spellings of a childless element
    // to IsEmpty. Verse and diagnostics can observe this through OuterXml.
    private static void NormalizeEmptyElements(XmlElement root)
    {
        XmlNode? node = root;
        while (node != null)
        {
            if (node.FirstChild is { } first)
            {
                node = first;
                continue;
            }
            if (node is XmlElement leaf && !leaf.IsEmpty)
                leaf.IsEmpty = true;
            while (node != root && node.NextSibling == null)
                node = node.ParentNode!;
            if (node == root)
                return;
            node = node.NextSibling;
        }
    }

    public static XmlDocument Combine(
        List<LoadableXmlAsset> assets,
        Dictionary<XmlNode, LoadableXmlAsset> sources
    )
    {
        var batch = batches.GetValue(assets, _ => new());
        batches.Remove(assets);
        var document = batch.Document;
        var defs = document.CreateElement("Defs");
        document.AppendChild(defs);
        foreach (var asset in assets)
        {
            bool owned = batch.Roots.Remove(asset, out var root);
            root ??= asset.xmlDoc?.DocumentElement;
            if (root == null)
            {
                Log.Error($"{asset.fullFolderPath}/{asset.name}: unknown parse failure");
                continue;
            }
            if (root.Name != "Defs")
                Log.Error(
                    $"{asset.fullFolderPath}/{asset.name}: root element named {root.Name}; should be named Defs"
                );
            if (owned)
            {
                while (root.FirstChild is { } node)
                {
                    defs.AppendChild(node);
                    sources.Add(node, asset);
                }
            }
            else
            {
                foreach (XmlNode node in root.ChildNodes)
                {
                    var copy = document.ImportNode(node, true);
                    defs.AppendChild(copy);
                    sources.Add(copy, asset);
                }
            }
        }
        return document;
    }
}

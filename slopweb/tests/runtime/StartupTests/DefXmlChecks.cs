using System.Xml;
using BrowserAdapters;

internal static class DefXmlChecks
{
    internal static void Run()
    {
        var settings = new XmlReaderSettings { IgnoreComments = true, IgnoreWhitespace = true };
        Verse.LoadableXmlAsset Read(string name, string xml)
        {
            var asset = new Verse.LoadableXmlAsset { name = name };
            using var reader = XmlReader.Create(new StringReader(xml), settings);
            BrowserDefXml.Read(asset.xmlDoc, reader, asset);
            return asset;
        }
        var assets = BrowserDefXml.Collect(
            false,
            _ =>
            {
                var last = Read("base", "<Defs><Thing Name='Base'><li></li></Thing></Defs>");
                try
                {
                    Read("broken", "<Defs><Thing/></Defs><second/>");
                    throw new Exception("Accepted a second XML root");
                }
                catch (XmlException) { }
                var first = Read(
                    "child",
                    "<Defs><Thing ParentName='Base'>a<![CDATA[b]]></Thing></Defs>"
                );
                return [first, last];
            }
        );
        var sources = new Dictionary<XmlNode, Verse.LoadableXmlAsset>();
        var doc = BrowserDefXml.Combine(assets, sources);
        if (
            doc.OuterXml
                != "<Defs><Thing ParentName=\"Base\">a<![CDATA[b]]></Thing><Thing Name=\"Base\"><li /></Thing></Defs>"
            || sources[doc.DocumentElement!.FirstChild!] != assets[0]
            || sources[doc.DocumentElement.LastChild!] != assets[1]
        )
            throw new Exception("Definition XML merge changed contents, order or source identity");
        if (Read("outside", "<Patch/>").xmlDoc.DocumentElement?.Name != "Patch")
            throw new Exception("Ordinary XML was captured outside definition loading");
    }
}

namespace Verse
{
    public sealed class LoadableXmlAsset
    {
        public XmlDocument xmlDoc = new();
        public string name = "",
            fullFolderPath = "";
    }

    public static class Log
    {
        public static void Error(string message) => throw new Exception(message);
    }
}

// Waylith keeps the native entry metadata and validates decoded bytes. Negative
// offsets identify immutable compressed files outside the startup mapping.
using System.Runtime.InteropServices.JavaScript;
using System.Security.Cryptography;
using System.Text.Json;

public partial class Probe
{
    public delegate void RegisterEcoMember(
        string name,
        long offset,
        int compressed,
        int size,
        uint crc,
        int codec
    );

    private sealed record EcoMember(string Hash, int Length)
    {
        public byte[]? Payload;
    }

    private static readonly List<EcoMember> ecoMembers = new();
    private static readonly Dictionary<string, int> ecoIndices = new(StringComparer.Ordinal);

    public static void RegisterEcoMembers(byte[] catalog, RegisterEcoMember register)
    {
        using var document = JsonDocument.Parse(catalog);
        foreach (var row in document.RootElement.EnumerateArray())
        {
            var hash = row[1].GetString()!;
            int compressed = row[2].GetInt32();
            if (hash.Length != 64 || !hash.All(char.IsAsciiHexDigitLower) || compressed < 0)
                throw new InvalidDataException("Invalid Eco payload metadata");
            int size = row[3].GetInt32(),
                codec = row[5].GetInt32();
            if (
                size < 0
                || codec is not (0 or 1)
                || (codec == 0 && size != compressed)
                || size > 32768L * compressed + 64
            )
                throw new InvalidDataException("Invalid Eco member metadata");
            if (!ecoIndices.TryGetValue(hash, out int index))
            {
                index = ecoMembers.Count;
                ecoMembers.Add(new(hash, compressed));
                ecoIndices.Add(hash, index);
            }
            if (ecoMembers[index].Length != compressed)
                throw new InvalidDataException("Conflicting Eco payload lengths");
            register(
                row[0].GetString()!,
                ~((long)index),
                compressed,
                size,
                row[4].GetUInt32(),
                codec
            );
        }
    }

    [JSImport("read", "eco-members")]
    private static partial byte[] FetchEcoPayload(string hash);

    public static ReadOnlySpan<byte> LooseEcoPayload(long offset)
    {
        var member = ecoMembers[checked((int)~offset)];
        if (member.Payload == null)
        {
            var data = FetchEcoPayload(member.Hash);
            if (
                data.Length != member.Length
                || Convert.ToHexStringLower(SHA256.HashData(data)) != member.Hash
            )
                throw new InvalidDataException("Invalid Eco payload: " + member.Hash);
            // Native callers may borrow a raw pointer after the managed call returns.
            var pinned = GC.AllocateUninitializedArray<byte>(data.Length, pinned: true);
            data.CopyTo(pinned, 0);
            member.Payload = pinned;
        }
        return member.Payload;
    }
}

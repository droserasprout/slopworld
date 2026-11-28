// Entry reads language files synchronously. Keep catalog directories visible to
// Verse while a selected translation is downloaded and validated before startup.

internal sealed class CoreLanguagePacks(string root)
{
    private readonly HashSet<string> deferred = new(StringComparer.Ordinal);
    private string? pending;
    private string? requested;

    internal void Register(string folder)
    {
        if (!ValidFolder(folder) || !deferred.Add(folder))
            throw new InvalidDataException("Invalid Core language folder");
        Directory.CreateDirectory(Path.Combine(root, folder));
    }

    private static bool ValidFolder(string folder) =>
        folder.Length != 0 && folder != "." && folder != ".." && Path.GetFileName(folder) == folder;

    // Verse matches the complete folder name, including any native-script suffix.
    // Only request an installed pack. Missing system locales keep native fallback.
    private bool Available(string folder) =>
        ValidFolder(folder)
        && (
            Directory.Exists(Path.Combine(root, folder))
            || File.Exists(Path.Combine(root, folder + ".tar"))
        );

    internal string Choose(string requested, string nativeDefault)
    {
        this.requested = Available(requested) ? requested : null;
        string folder = this.requested ?? nativeDefault;
        pending = deferred.Contains(folder) ? folder : null;
        return pending ?? "";
    }

    // A failed fetch (or a preference loaded later by Verse) must never promote
    // an empty catalog directory to the active language. English is in Core.
    internal string StartupLanguage(string nativePreference) =>
        requested != null && !deferred.Contains(requested) ? requested
        : deferred.Contains(nativePreference) ? "English"
        : nativePreference;

    private DirectoryInfo? staging;

    internal void Add(string name, byte[] bytes)
    {
        var folder = pending ?? throw new InvalidOperationException("No selected language");
        if (
            name != folder + ".tar"
            && (
                !name.StartsWith(folder + "/", StringComparison.Ordinal)
                || name.Split('/').Any(part => part is "" or "." or "..")
                || name.Contains('\\')
                || name.EndsWith(".dll", StringComparison.OrdinalIgnoreCase)
            )
        )
            throw new InvalidDataException("Unexpected language file");

        staging ??= Directory.CreateDirectory(
            Path.Combine(root, ".install-" + Guid.NewGuid().ToString("N"))
        );
        var path = Path.Combine(staging.FullName, name);
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        using var file = new FileStream(path, FileMode.CreateNew);
        file.Write(bytes);
    }

    internal void Finish(bool commit)
    {
        try
        {
            if (!commit)
                return;
            if (pending == null || staging == null)
                throw new InvalidDataException("Empty language selection");
            var source = staging.GetFileSystemInfos().Single();
            var placeholder = Path.Combine(root, pending);
            Directory.Delete(placeholder);
            try
            {
                if (source is FileInfo tar)
                    tar.MoveTo(placeholder + ".tar");
                else
                    ((DirectoryInfo)source).MoveTo(placeholder);
            }
            catch
            {
                Directory.CreateDirectory(placeholder);
                throw;
            }
            deferred.Remove(pending);
            pending = null;
        }
        finally
        {
            staging?.Delete(true);
            staging = null;
        }
    }
}

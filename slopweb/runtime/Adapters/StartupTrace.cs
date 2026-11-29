using System.Diagnostics;
using System.Text.Json.Serialization;

namespace BrowserAdapters;

// Startup timing owner for woven loader stages. RuntimeServices receives the
// installed DeepProfiler and static-constructor hooks; EntryReport publishes the
// records. Each record marks a stage start, so a stage lasts until the next one.
public static class StartupTrace
{
    // DoPlayLoad emits a few hundred stage starts; the cap bounds world/map traces.
    private const int Capacity = 4096;
    private static readonly long origin = Stopwatch.GetTimestamp();
    private static readonly List<StartupStage> stages = new();

    public static int OmittedCount { get; private set; }

    public static IReadOnlyList<StartupStage> Stages => stages;

    public static void Record(string stage)
    {
        if (stages.Count >= Capacity)
        {
            OmittedCount++;
            return;
        }
        // Do not sample GC.GetTotalMemory here: on Mono SGen it walks every major
        // block's free list under the GC lock and added seconds to startup.
        // The browser's stage marks record the WASM heap instead.
        stages.Add(
            new StartupStage(
                stage,
                Math.Round(Stopwatch.GetElapsedTime(origin).TotalMilliseconds, 1)
            )
        );
    }
}

public sealed record StartupStage(
    [property: JsonPropertyName("stage")] string Stage,
    [property: JsonPropertyName("ms")] double Ms
);

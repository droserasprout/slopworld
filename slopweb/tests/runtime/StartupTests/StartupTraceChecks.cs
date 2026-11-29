using BrowserAdapters;

internal static class StartupTraceChecks
{
    // StartupTrace is process-wide, so this check owns its first records.
    internal static void Run()
    {
        StartupTrace.Record("first");
        StartupTrace.Record("second");
        var stages = StartupTrace.Stages;
        if (stages.Count != 2 || stages[0].Stage != "first" || stages[1].Stage != "second")
            throw new Exception("Startup stages lost their order");
        if (stages[0].Ms < 0 || stages[1].Ms < stages[0].Ms)
            throw new Exception("Startup stage timing is not monotonic");
        for (var i = 0; i < 5000; i++)
            StartupTrace.Record("bulk");
        if (StartupTrace.Stages.Count != 4096 || StartupTrace.OmittedCount != 5000 + 2 - 4096)
            throw new Exception("Startup trace exceeded its capacity without counting omissions");
    }
}

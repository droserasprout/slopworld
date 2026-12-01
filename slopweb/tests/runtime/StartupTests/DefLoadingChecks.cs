using System.Collections;
using BrowserAdapters;

internal static class DefLoadingChecks
{
    class Base;

    sealed class Derived : Base;

    sealed class Other;

    static void Expect(bool condition, string message)
    {
        if (!condition)
            throw new Exception(message);
    }

    internal static void Run()
    {
        CopyMatchesNativeFilter();
        DuplicateNodeScanSkipsUnreachableAssemblies();
    }

    static void CopyMatchesNativeFilter()
    {
        object?[] items = [new Derived(), new Other(), null, new Base(), new Derived()];
        var list = new List<object?>(items);
        bool Same<T>() => BrowserDefIndex.OfType<T>(list).SequenceEqual(list.OfType<T>());

        Expect(Same<Base>(), "Filtering outside the copy changed results");
        var copied = 0;
        BrowserDefIndex.CopyAll(
            [typeof(Base), typeof(Derived), typeof(Other), typeof(string)],
            type =>
            {
                // Copies run in parallel; a plain increment can lose updates.
                Interlocked.Increment(ref copied);
                Expect(Same<Base>() && Same<Derived>(), "Indexed filter lost order or subclasses");
                Expect(Same<Other>() && Same<string>() && Same<object>(), "Indexed filter differs");
            }
        );
        Expect(copied == 4, "Copy skipped definition types");

        // A list that changes during the copy falls back to the native filter.
        BrowserDefIndex.CopyAll(
            [typeof(Base)],
            _ =>
            {
                Expect(Same<Base>(), "First indexed read differs");
                list.Add(new Derived());
                Expect(Same<Base>(), "Changed list served a stale index");
            }
        );

        try
        {
            BrowserDefIndex.CopyAll(
                [typeof(Base)],
                _ => BrowserDefIndex.CopyAll([typeof(Base)], _ => { })
            );
            throw new Exception("Nested definition copy was accepted");
        }
        catch (AggregateException error) when (error.InnerException is InvalidOperationException)
        { }
        BrowserDefIndex.CopyAll([typeof(Base)], _ => { });
        Expect(Same<Base>(), "Failed copy left its scope installed");
    }

    static void DuplicateNodeScanSkipsUnreachableAssemblies()
    {
        // This assembly references System.Linq; CoreLib does not.
        var names = new HashSet<string> { "existing" };
        var scan = BrowserXmlInheritance.TypesToScan(
            names,
            ["game"],
            typeof(Enumerable),
            [typeof(object), typeof(Enumerable), typeof(DefLoadingChecks), typeof(IList)]
        );
        Expect(
            scan.SequenceEqual([typeof(DefLoadingChecks)]),
            "Scan kept game or unreachable types"
        );
        Expect(names.SetEquals(["existing", "game"]), "Recorded game fields were not added");
    }
}

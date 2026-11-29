// Verse copies mod definitions into each DefDatabase<T> by filtering every mod's
// definition list once per definition type. The interpreter makes that quadratic
// scan expensive. While the copy runs the lists are stable, so each list is grouped
// by runtime type once and every OfType<T> is answered from those groups in the
// original list order. Outside the copy, and for any list whose count changed,
// the native filter runs unchanged.
using System.Collections;

namespace BrowserAdapters;

public static class BrowserDefIndex
{
    static readonly object gate = new();
    static Dictionary<IList, Index>? copying;

    // Replaces the copy stage's Parallel.ForEach and keeps its result.
    public static ParallelLoopResult CopyAll(IEnumerable<Type> defTypes, Action<Type> copy)
    {
        lock (gate)
        {
            if (copying != null)
                throw new InvalidOperationException("Definition copy is already running");
            copying = new(ReferenceEqualityComparer.Instance);
        }
        try
        {
            return Parallel.ForEach(defTypes, copy);
        }
        finally
        {
            lock (gate)
                copying = null;
        }
    }

    // Same contract as Enumerable.OfType<T>: non-null items assignable to T, in order.
    public static IEnumerable<T> OfType<T>(IEnumerable source)
    {
        Index? index = null;
        if (source is IList list)
            lock (gate)
                if (copying != null && !copying.TryGetValue(list, out index))
                    copying[list] = index = new Index(list);
        return index != null && index.Count == ((IList)source).Count
            ? index.Of<T>()
            : Enumerable.OfType<T>(source);
    }

    sealed class Index
    {
        public readonly int Count;
        readonly object?[] items;
        readonly Dictionary<Type, List<int>> positions = [];

        public Index(IList list)
        {
            Count = list.Count;
            items = new object?[Count];
            for (var i = 0; i < Count; i++)
            {
                if (list[i] is not { } item)
                    continue;
                items[i] = item;
                var type = item.GetType();
                if (!positions.TryGetValue(type, out var at))
                    positions[type] = at = [];
                at.Add(i);
            }
        }

        public T[] Of<T>()
        {
            List<int>? order = null;
            var merged = false;
            foreach (var (type, at) in positions)
            {
                if (!typeof(T).IsAssignableFrom(type))
                    continue;
                if (order == null)
                    order = at;
                else
                {
                    if (!merged)
                        order = [.. order];
                    merged = true;
                    order.AddRange(at);
                }
            }
            if (order == null)
                return [];
            if (merged)
                order.Sort();
            var result = new T[order.Count];
            for (var i = 0; i < result.Length; i++)
                result[i] = (T)items[order[i]]!;
            return result;
        }
    }
}

using System.Linq;
using Google.Protobuf;

namespace SlopWorld.Tests
{
    static class LiveScreenDeltasTests
    {
        static byte[] Full(ulong seq, params string[] lines)
        {
            var screen = new Wire.ScreenView { Name = "a", Seq = seq };
            screen.Lines.Add(lines);
            return new Wire.Event { Screen = screen }.ToByteArray();
        }

        static byte[] Delta(ulong seq, ulong baseSeq, uint shift, params (uint, string)[] rows)
        {
            var screen = new Wire.ScreenView
            {
                Name = "a",
                Seq = seq,
                BaseSeq = baseSeq,
                Shift = shift,
            };
            foreach (var (row, line) in rows)
            {
                screen.DeltaRows.Add(row);
                screen.Lines.Add(line);
            }
            return new Wire.Event { Screen = screen }.ToByteArray();
        }

        static Wire.ScreenView Next(IncomingMessageQueue queue)
        {
            AssertEx.True(queue.TryDequeue(out var received), "queued event");
            return received.Value.Screen;
        }

        public static void DeltasRebuildCompleteFramesBeforeCoalescing()
        {
            var queue = new IncomingMessageQueue();
            AssertEx.Equal(
                IncomingEnqueueResult.Accepted,
                queue.Enqueue(Full(1, "1", "2", "3")),
                "complete frame"
            );
            queue.Enqueue(Delta(2, 1, 0, (1, "x")));
            // Scroll by one: the retained rows move up and the vacated row is replaced.
            queue.Enqueue(Delta(3, 2, 1, (2, "4")));

            // Only the newest live frame stays queued, and it carries every row.
            var screen = Next(queue);
            AssertEx.Sequence(new[] { "x", "3", "4" }, screen.Lines, "rebuilt rows");
            AssertEx.False(screen.HasBaseSeq, "complete after expansion");
            AssertEx.Equal(0, screen.DeltaRows.Count, "delta rows cleared");
            AssertEx.False(queue.TryDequeue(out _), "older frames coalesced");
        }

        public static void VacatedRowsAreEmptyWithoutReplacement()
        {
            var queue = new IncomingMessageQueue();
            queue.Enqueue(Full(1, "1", "2", "3"));
            queue.Enqueue(Delta(2, 1, 2));
            AssertEx.Sequence(new[] { "3", "", "" }, Next(queue).Lines, "shifted rows");
        }

        public static void DeltasWithoutTheirBaselineDesynchronize()
        {
            var orphan = new IncomingMessageQueue();
            AssertEx.Equal(
                IncomingEnqueueResult.Desynchronized,
                orphan.Enqueue(Delta(2, 1, 0, (0, "x"))),
                "no baseline"
            );

            var stale = new IncomingMessageQueue();
            stale.Enqueue(Full(5, "1"));
            AssertEx.Equal(
                IncomingEnqueueResult.Desynchronized,
                stale.Enqueue(Delta(7, 6, 0, (0, "x"))),
                "wrong base sequence"
            );

            var outside = new IncomingMessageQueue();
            outside.Enqueue(Full(1, "1"));
            AssertEx.Equal(
                IncomingEnqueueResult.Desynchronized,
                outside.Enqueue(Delta(2, 1, 0, (3, "x"))),
                "row outside the viewport"
            );
        }

        public static void ACompleteFrameRestartsTheBaseline()
        {
            var queue = new IncomingMessageQueue();
            queue.Enqueue(Full(1, "1", "2"));
            queue.Enqueue(Full(4, "a", "b"));
            queue.Enqueue(Delta(5, 4, 0, (1, "c")));
            AssertEx.Sequence(new[] { "a", "c" }, Next(queue).Lines, "rows after reset");
        }
    }
}

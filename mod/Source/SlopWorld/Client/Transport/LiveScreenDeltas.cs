using System;
using System.Collections.Generic;

namespace SlopWorld
{
    // Rebuilds live ScreenView row deltas into complete frames in wire order, before the
    // incoming queue coalesces live frames. The daemon sends a delta only against the
    // previous live frame of the same pane on this socket, so the stream and this state
    // stay in lockstep; any mismatch is a desynchronized stream and closes the socket.
    // One producer thread owns an instance for one connection.
    internal sealed class LiveScreenDeltas
    {
        sealed class Baseline
        {
            // A complete frame keeps its payload until a delta needs its rows.
            public byte[] Payload;
            public ulong Seq;
            public string[] Lines;
        }

        readonly Dictionary<string, Baseline> _panes = new Dictionary<string, Baseline>(
            StringComparer.Ordinal
        );

        // Record a complete live frame or expand a delta in place. Throws FormatException
        // when the delta cannot apply to this connection's last frame of the pane.
        public void Observe(ReceivedEvent received, byte[] payload)
        {
            string name = received.LiveName;
            if (name == null)
                return;
            if (received.IsDeferredLive)
            {
                // The canonical validator admits only complete frames.
                _panes[name] = new Baseline { Payload = payload };
                return;
            }
            var screen = received.Value.Screen;
            if (!screen.HasBaseSeq)
            {
                _panes[name] = new Baseline { Payload = payload };
                return;
            }
            if (!_panes.TryGetValue(name, out var baseline))
                throw new FormatException($"screen delta for {name} has no baseline");
            Materialize(baseline);
            if (baseline.Seq != screen.BaseSeq)
                throw new FormatException(
                    $"screen delta for {name} expects {screen.BaseSeq}, have {baseline.Seq}"
                );
            var lines = Apply(baseline.Lines, screen);
            screen.ClearBaseSeq();
            screen.Shift = 0;
            screen.DeltaRows.Clear();
            screen.Lines.Clear();
            screen.Lines.Add(lines);
            baseline.Seq = screen.Seq;
            baseline.Lines = lines;
        }

        static void Materialize(Baseline baseline)
        {
            if (baseline.Payload == null)
                return;
            var screen = Wire.Event.Parser.ParseFrom(baseline.Payload).Screen;
            baseline.Seq = screen.Seq;
            baseline.Lines = new string[screen.Lines.Count];
            screen.Lines.CopyTo(baseline.Lines, 0);
            baseline.Payload = null;
        }

        internal static string[] Apply(string[] before, Wire.ScreenView delta)
        {
            if (delta.DeltaRows.Count != delta.Lines.Count)
                throw new FormatException("screen delta rows and lines differ in length");
            int rows = before.Length;
            long shift = delta.Shift;
            var after = new string[rows];
            for (int row = 0; row < rows; row++)
                after[row] = row + shift < rows ? before[row + shift] : string.Empty;
            for (int i = 0; i < delta.DeltaRows.Count; i++)
            {
                uint row = delta.DeltaRows[i];
                if (row >= rows)
                    throw new FormatException($"screen delta row {row} is outside {rows} rows");
                after[row] = delta.Lines[i];
            }
            return after;
        }
    }
}

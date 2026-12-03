using System;
using System.Collections.Generic;
using System.Linq;

namespace SlopWorld
{
    class TerminalIO
    {
        readonly Func<Wire.ClientMessage, bool> _send;

        // Desired subscriptions survive disconnection and replay when the transport reconnects.
        readonly HashSet<string> _subs = new HashSet<string>();

        public TerminalIO(HubTransport transport)
            : this(transport.TrySend) { }

        internal TerminalIO(Func<Wire.ClientMessage, bool> send)
        {
            _send = send;
        }

        internal TerminalIO(Action<Wire.ClientMessage> send)
            : this(message =>
            {
                send(message);
                return true;
            }) { }

        public void Subscribe(string name)
        {
            _subs.Add(name);
            Sub(name);
        }

        void Sub(string name) =>
            _send(
                new Wire.ClientMessage
                {
                    // The incoming queue expands row deltas before coalescing.
                    Sub = new Wire.NameReq { Name = name, RowDelta = true },
                }
            );

        void Unsub(string name) =>
            _send(new Wire.ClientMessage { Unsub = new Wire.NameReq { Name = name } });

        public void Unsubscribe(string name)
        {
            _subs.Remove(name);
            Unsub(name);
        }

        public void Rename(string oldName, string newName)
        {
            if (oldName == newName || !_subs.Remove(oldName))
                return;
            Unsub(oldName);
            // A subscribed destination already owns its subscription; do not send it twice.
            if (_subs.Add(newName))
                Sub(newName);
        }

        public void Resubscribe()
        {
            foreach (var name in _subs.ToList())
                Sub(name);
        }

        public bool SendKeys(string name, IEnumerable<string> keys, bool literal) =>
            _send(
                new Wire.ClientMessage
                {
                    Keys = new Wire.KeysReq
                    {
                        Name = name,
                        Keys = { keys },
                        Literal = literal,
                    },
                }
            );

        public bool SendKeysForRun(
            string name,
            IEnumerable<string> keys,
            bool literal,
            ulong runId
        ) =>
            _send(
                new Wire.ClientMessage
                {
                    Keys = new Wire.KeysReq
                    {
                        Name = name,
                        Keys = { keys },
                        Literal = literal,
                        RunId = runId,
                    },
                }
            );

        public void RequestScroll(string name, int off, ulong requestId) =>
            _send(
                new Wire.ClientMessage
                {
                    Scroll = new Wire.ScrollReq
                    {
                        Name = name,
                        Off = checked((uint)off),
                        RequestId = requestId,
                    },
                }
            );

        public void SendMouse(
            string name,
            string action,
            int button,
            int col,
            int row,
            int count = 1
        ) =>
            _send(
                new Wire.ClientMessage
                {
                    Mouse = new Wire.MouseReq
                    {
                        Name = name,
                        Action = action,
                        Button = checked((uint)button),
                        Col = (uint)Math.Max(0, col),
                        Row = (uint)Math.Max(0, row),
                        Count = checked((uint)count),
                    },
                }
            );

        public void Paste(string name, string text) =>
            _send(
                new Wire.ClientMessage
                {
                    Paste = new Wire.PasteReq { Name = name, Text = text },
                }
            );

        public void PasteImage(string name, byte[] bytes, ulong runId) =>
            _send(
                new Wire.ClientMessage
                {
                    Paste = new Wire.PasteReq
                    {
                        Name = name,
                        RunId = runId,
                        ImageData = Google.Protobuf.ByteString.CopyFrom(bytes),
                    },
                }
            );

        // Delayed clipboard reads retain the target run identity.
        public void PasteForRun(string name, string text, ulong runId) =>
            _send(
                new Wire.ClientMessage
                {
                    Paste = new Wire.PasteReq
                    {
                        Name = name,
                        Text = text,
                        RunId = runId,
                    },
                }
            );

        public void PastePrompt(string name, string prompt, List<string> randomTips) =>
            _send(
                new Wire.ClientMessage
                {
                    PastePrompt = new Wire.PastePromptReq
                    {
                        Name = name,
                        Prompt = prompt,
                        RandomTips = { randomTips ?? Enumerable.Empty<string>() },
                    },
                }
            );

        internal static Func<string, int, int, bool> AllowResize { get; set; }

        public void Resize(string name, int cols, int rows)
        {
            if (AllowResize?.Invoke(name, cols, rows) == false)
                return;
            _send(
                new Wire.ClientMessage
                {
                    Resize = new Wire.ResizeReq
                    {
                        Name = name,
                        Cols = checked((uint)cols),
                        Rows = checked((uint)rows),
                    },
                }
            );
        }

        public void RefreshPanels() =>
            _send(new Wire.ClientMessage { Redraw = new Wire.RedrawReq() });

        public void RefreshPanels(int cols, int rows) =>
            _send(
                new Wire.ClientMessage
                {
                    Redraw = new Wire.RedrawReq
                    {
                        Cols = checked((uint)cols),
                        Rows = checked((uint)rows),
                    },
                }
            );
    }
}

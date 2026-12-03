using System;
using System.Collections.Concurrent;
using System.IO;
using System.Net.Security;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Threading;
using System.Threading.Tasks;

namespace SlopWorld
{
    // Support binary Protobuf frames, ping/pong, and connection closure.
    // TcpClient keeps framing and queue admission under this transport's ownership.
    // Read on a background thread. Callers retrieve queued events through Incoming.
    internal interface IHubSocket : IDisposable
    {
        bool Connected { get; }
        string LastError { get; }
        IncomingMessageQueue Incoming { get; }
        Task<bool> ConnectAsync(ConnectionInfo connection, CancellationToken cancellation);
        bool SendBinary(byte[] text);
        bool FlushOutgoing(int timeoutMs);
    }

    public partial class MiniWebSocket : IDisposable, IHubSocket
    {
        internal readonly IncomingMessageQueue Incoming = new IncomingMessageQueue();

        sealed class OutgoingMessage
        {
            public byte[] Payload;
            public TaskCompletionSource<bool> Completion;
        }

        readonly ConcurrentQueue<OutgoingMessage> _outgoing =
            new ConcurrentQueue<OutgoingMessage>();

        // Limit frame allocations while allowing terminal screens with encoded SGR text.
        const long MaxFrame = 32L * 1024 * 1024;

        // A peer can split one message across multiple frames.
        // Limit the combined message size as well as individual frame allocations.
        const long MaxFragmentedMessage = 32L * 1024 * 1024;

        internal const string Protocol = "slopworld.protobuf.v2";
        internal const string DeflateProtocol = "slopworld.protobuf.v2.deflate";

        // Set when the daemon selects DeflateProtocol. Only the reader thread uses it.
        MessageInflater _inflater;
        public bool Compressed => _inflater != null;

        volatile bool _connected;
        public bool Connected => _connected;
        public string LastError { get; private set; }
        public int OutgoingCount => _outgoing.Count;

        IncomingMessageQueue IHubSocket.Incoming => Incoming;

        TcpClient _tcp;
        Stream _net;
        Thread _reader;
        Thread _writer;
        volatile bool _closing;
        readonly object _sendLock = new object();
        readonly AutoResetEvent _sendSignal = new AutoResetEvent(false);
        readonly RandomNumberGenerator _rng = RandomNumberGenerator.Create();

        Task<bool> IHubSocket.ConnectAsync(
            ConnectionInfo connection,
            CancellationToken cancellation
        )
        {
            cancellation.ThrowIfCancellationRequested();
            return Task.FromResult(
                Connect(
                    connection.Host,
                    connection.Port,
                    connection.PathPrefix + WireProtocol.WsPath,
                    connection.Token,
                    3000,
                    connection.UseTls,
                    cancellation
                )
            );
        }

        public bool Connect(
            string host,
            int port,
            string path,
            string token,
            int timeoutMs = 3000,
            bool useTls = false
        ) => Connect(host, port, path, token, timeoutMs, useTls, CancellationToken.None);

        bool Connect(
            string host,
            int port,
            string path,
            string token,
            int timeoutMs,
            bool useTls,
            CancellationToken cancellation
        )
        {
            try
            {
                LastError = null;
                _closing = false;
                _tcp = new TcpClient { NoDelay = true };
                using var stopHandshake = cancellation.Register(_tcp.Close);
                var ar = _tcp.BeginConnect(host, port, null, null);
                if (!ar.AsyncWaitHandle.WaitOne(timeoutMs) || !_tcp.Connected)
                {
                    LastError = "connection timed out";
                    Cleanup();
                    return false;
                }
                _tcp.EndConnect(ar);
                // ConnectTimeout covers only the TCP handshake.
                // TLS authentication and the HTTP upgrade run on the connection worker.
                // Limit its socket waits so an unresponsive server cannot block the game indefinitely.
                _tcp.ReceiveTimeout = timeoutMs;
                _tcp.SendTimeout = timeoutMs;
                _net = _tcp.GetStream();
                if (useTls)
                {
                    // Authenticate the endpoint hostname with platform certificate validation
                    // before sending the upgrade request or its token.
                    var tls = new SslStream(_net, false);
                    _net = tls;
                    tls.ReadTimeout = timeoutMs;
                    tls.WriteTimeout = timeoutMs;
                    tls.AuthenticateAsClient(host);
                }

                var keyBytes = new byte[16];
                _rng.GetBytes(keyBytes);
                string key = Convert.ToBase64String(keyBytes);

                var req = new StringBuilder();
                req.Append("GET ").Append(path).Append(" HTTP/1.1\r\n");
                req.Append("Host: ")
                    .Append(ConnectionInfo.FormatAuthority(host, port))
                    .Append("\r\n");
                req.Append("Upgrade: websocket\r\n");
                req.Append("Connection: Upgrade\r\n");
                req.Append("Sec-WebSocket-Key: ").Append(key).Append("\r\n");
                req.Append("Sec-WebSocket-Version: 13\r\n");
                // Older daemons select plain v2. Some peers reject spaces in this list.
                req.Append("Sec-WebSocket-Protocol: ")
                    .Append(DeflateProtocol)
                    .Append(',')
                    .Append(Protocol)
                    .Append("\r\n");
                if (!string.IsNullOrEmpty(token))
                    req.Append(WireProtocol.TokenHeader).Append(": ").Append(token).Append("\r\n");
                req.Append("\r\n");

                var bytes = Encoding.ASCII.GetBytes(req.ToString());
                _net.Write(bytes, 0, bytes.Length);

                string response = ReadHandshake();
                if (!ValidHandshake(response, key, out string status, out bool compressed))
                {
                    LastError =
                        status == null ? "no handshake response" : $"handshake refused: {status}";
                    Cleanup();
                    return false;
                }

                // An established WebSocket can remain idle indefinitely.
                // Let the background reader wait without reconnecting because of inactivity.
                // Keep the socket send timeout for queued frames.
                _net.ReadTimeout = Timeout.Infinite;
                _inflater?.Dispose();
                _inflater = compressed
                    ? new MessageInflater(IncomingMessageQueue.MaxMessageBytes)
                    : null;
                _connected = true;
                _writer = new Thread(WriteLoop)
                {
                    IsBackground = true,
                    Name = "SlopWorld WS writer",
                };
                _reader = new Thread(ReadLoop) { IsBackground = true, Name = "SlopWorld WS" };
                _writer.Start();
                _reader.Start();
                return true;
            }
            catch (Exception e)
            {
                LastError = e.Message;
                Cleanup();
                return false;
            }
        }

        // Read one byte at a time to avoid consuming frame data after the handshake.
        string ReadHandshake()
        {
            var sb = new StringBuilder();
            int consecutive = 0;
            while (sb.Length < 8192)
            {
                int b = _net.ReadByte();
                if (b < 0)
                    return null;
                sb.Append((char)b);
                if (b == '\n')
                {
                    consecutive++;
                    if (consecutive == 2)
                        break;
                }
                else if (b != '\r')
                {
                    consecutive = 0;
                }
            }
            return consecutive == 2 ? sb.ToString() : null;
        }

        static bool ValidHandshake(
            string response,
            string key,
            out string status,
            out bool compressed
        )
        {
            status = null;
            compressed = false;
            if (response == null)
                return false;

            var lines = response.Split(new[] { "\r\n", "\n" }, StringSplitOptions.None);
            if (lines.Length == 0)
                return false;
            status = lines[0].Trim();
            if (
                !status.StartsWith("HTTP/1.1 101 ", StringComparison.Ordinal)
                && status != "HTTP/1.1 101"
            )
                return false;

            string upgrade = null;
            string connection = null;
            string accept = null;
            string protocol = null;
            for (int i = 1; i < lines.Length; i++)
            {
                int colon = lines[i].IndexOf(':');
                if (colon <= 0)
                    continue;
                string name = lines[i].Substring(0, colon).Trim();
                string value = lines[i].Substring(colon + 1).Trim();
                if (name.Equals("Sec-WebSocket-Protocol", StringComparison.OrdinalIgnoreCase))
                    protocol = value;
                else if (name.Equals("Upgrade", StringComparison.OrdinalIgnoreCase))
                    upgrade = value;
                else if (name.Equals("Connection", StringComparison.OrdinalIgnoreCase))
                    connection = value;
                else if (name.Equals("Sec-WebSocket-Accept", StringComparison.OrdinalIgnoreCase))
                    accept = value;
            }

            if (!string.Equals(upgrade, "websocket", StringComparison.OrdinalIgnoreCase))
                return false;
            if (
                connection == null
                || !Array.Exists(
                    connection.Split(','),
                    v => v.Trim().Equals("Upgrade", StringComparison.OrdinalIgnoreCase)
                )
            )
                return false;

            byte[] challenge = Encoding.ASCII.GetBytes(
                key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
            );
            string expected;
            // RFC 6455 section 4.2.2 requires SHA-1 for Sec-WebSocket-Accept.
#pragma warning disable CA5350 // Do Not Use Weak Cryptographic Algorithms
            expected = Convert.ToBase64String(SHA1.HashData(challenge));
#pragma warning restore CA5350
            compressed = protocol == DeflateProtocol;
            return (protocol == Protocol || compressed)
                && string.Equals(accept, expected, StringComparison.Ordinal);
        }

        public bool SendBinary(byte[] text)
        {
            if (!Connected || (text == null || text.Length == 0))
                return false;
            _outgoing.Enqueue(new OutgoingMessage { Payload = text });
            _sendSignal.Set();
            return true;
        }

        // Final shutdown sends must reach the stream before disposal kills the writer.
        // A FIFO barrier includes the in-flight write, unlike observing queue emptiness.
        public bool FlushOutgoing(int timeoutMs)
        {
            if (!Connected)
                return false;
            var completion = new TaskCompletionSource<bool>(
                TaskCreationOptions.RunContinuationsAsynchronously
            );
            _outgoing.Enqueue(new OutgoingMessage { Completion = completion });
            _sendSignal.Set();
            return completion.Task.Wait(timeoutMs) && completion.Task.Result;
        }

        void WriteLoop()
        {
            try
            {
                while (!_closing)
                {
                    if (!_outgoing.TryDequeue(out var message))
                    {
                        _sendSignal.WaitOne(250);
                        continue;
                    }

                    bool written = false;
                    try
                    {
                        lock (_sendLock)
                        {
                            if (_closing || _net == null)
                                break;
                            if (message.Payload != null)
                                WriteFrame(0x2, message.Payload);
                            written = true;
                        }
                    }
                    finally
                    {
                        message.Completion?.TrySetResult(written);
                    }
                }
            }
            catch (Exception e)
            {
                if (!_closing)
                    LastError = e.Message;
            }
            finally
            {
                if (!_closing)
                {
                    _closing = true;
                    Cleanup();
                    _connected = false;
                    _sendSignal.Set();
                }
            }
        }

        void ReadLoop()
        {
            try
            {
                var frag = new MemoryStream();
                int fragOpcode = 0;

                while (!_closing)
                {
                    var frame = ReadFrame(fragOpcode, frag.Length);
                    if (frame == null)
                        break;

                    var payload = frame.Payload;

                    switch (frame.Opcode)
                    {
                        case 0x0: // continuation
                            frag.Write(payload, 0, payload.Length);
                            if (frame.Fin)
                            {
                                if (fragOpcode == 0x2)
                                    EnqueueIncoming(frag.ToArray());
                                frag.SetLength(0);
                                fragOpcode = 0;
                            }
                            break;

                        case 0x2: // binary
                            if (frame.Fin)
                            {
                                EnqueueIncoming(payload);
                            }
                            else
                            {
                                fragOpcode = 0x2;
                                frag.SetLength(0);
                                frag.Write(payload, 0, payload.Length);
                            }
                            break;

                        case 0x8: // close
                            ValidateClosePayload(payload);
                            lock (_sendLock)
                            {
                                // Echo the valid status/reason before closing the transport. The
                                // writer rechecks closing under this lock before sending more data.
                                if (!_closing && _net != null)
                                    WriteFrame(0x8, payload);
                                _closing = true;
                            }
                            break;

                        case 0x9: // ping -> pong with same payload
                            lock (_sendLock)
                                WriteFrame(0xA, payload);
                            break;
                    }
                }
            }
            catch (Exception e)
            {
                if (!_closing)
                    LastError = e.Message;
            }
            finally
            {
                _closing = true;
                Cleanup();
                _connected = false;
                _sendSignal.Set();
            }
        }

        void EnqueueIncoming(byte[] text)
        {
            // Inflate on the reader thread so the game frame only sees Protobuf events.
            // A codec failure propagates and closes the socket.
            if (_inflater != null)
                text = _inflater.Inflate(text);
            switch (Incoming.Enqueue(text))
            {
                case IncomingEnqueueResult.Accepted:
                    return;
                case IncomingEnqueueResult.Closed:
                    throw new IOException("websocket incoming queue closed");
                case IncomingEnqueueResult.Desynchronized:
                    throw new IOException("websocket screen delta does not match its baseline");
                case IncomingEnqueueResult.Oversized:
                    throw new IOException(
                        $"websocket message exceeds {IncomingMessageQueue.MaxMessageBytes} bytes"
                    );
            }
        }

        public void Dispose()
        {
            _closing = true;
            _connected = false;
            Incoming.Close();
            _sendSignal.Set();
            Cleanup();
            GC.SuppressFinalize(this);
        }

        void Cleanup()
        {
            while (_outgoing.TryDequeue(out var message))
                message.Completion?.TrySetResult(false);
            try
            {
                _net?.Close();
            }
            catch { }
            try
            {
                _tcp?.Close();
            }
            catch { }
            Incoming.Close();
            _net = null;
            _tcp = null;
        }
    }
}

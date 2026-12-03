using System;
using System.IO;
using System.IO.Compression;

namespace SlopWorld
{
    // Decodes slopworld.protobuf.v2.deflate messages, which must arrive in order.
    // After any failure the stream is unusable: close the socket and reconnect.
    // slopd/src/shared/socket_deflate.rs owns the format.
    internal sealed class MessageInflater : IDisposable
    {
        static readonly byte[] SyncTail = { 0, 0, 0xff, 0xff };

        readonly SegmentFeed _feed = new SegmentFeed();
        readonly DeflateStream _stream;
        readonly long _maxMessage;
        readonly byte[] _chunk = new byte[16 * 1024];

        public MessageInflater(long maxMessage)
        {
            _maxMessage = maxMessage;
            _stream = new DeflateStream(_feed, CompressionMode.Decompress);
        }

        public byte[] Inflate(byte[] segment)
        {
            _feed.Load(segment, SyncTail);
            using var output = new MemoryStream();
            // DeflateStream returns 0 once the segment is consumed and keeps its
            // window for the next segment, because the stream never ends.
            int read;
            while ((read = _stream.Read(_chunk, 0, _chunk.Length)) > 0)
            {
                if (output.Length + read > _maxMessage)
                    throw new IOException("inflated websocket message is too large");
                output.Write(_chunk, 0, read);
            }
            if (!_feed.Consumed)
                throw new IOException("compressed websocket message was not fully consumed");
            return output.ToArray();
        }

        public void Dispose() => _stream.Dispose();

        // Serves exactly one segment plus its restored tail, then reports end of input.
        sealed class SegmentFeed : Stream
        {
            byte[] _segment = Array.Empty<byte>();
            byte[] _tail = Array.Empty<byte>();
            int _position;

            public bool Consumed => _position == _segment.Length + _tail.Length;

            public void Load(byte[] segment, byte[] tail)
            {
                _segment = segment;
                _tail = tail;
                _position = 0;
            }

            public override int Read(byte[] buffer, int offset, int count)
            {
                int copied = 0;
                while (copied < count && !Consumed)
                {
                    bool inSegment = _position < _segment.Length;
                    byte[] source = inSegment ? _segment : _tail;
                    int start = inSegment ? _position : _position - _segment.Length;
                    int n = Math.Min(count - copied, source.Length - start);
                    Buffer.BlockCopy(source, start, buffer, offset + copied, n);
                    copied += n;
                    _position += n;
                }
                return copied;
            }

            public override bool CanRead => true;
            public override bool CanSeek => false;
            public override bool CanWrite => false;
            public override long Length => throw new NotSupportedException();
            public override long Position
            {
                get => throw new NotSupportedException();
                set => throw new NotSupportedException();
            }

            public override void Flush() { }

            public override long Seek(long offset, SeekOrigin origin) =>
                throw new NotSupportedException();

            public override void SetLength(long value) => throw new NotSupportedException();

            public override void Write(byte[] buffer, int offset, int count) =>
                throw new NotSupportedException();
        }
    }
}

using System;
using System.IO;
using System.Threading;
using System.Threading.Tasks;

// WinRT's MPEG-TS reader requires a seekable source. Retain a bounded window
// and satisfy its end-of-file format probe with a packet-aligned sample.
// The presentation is live: the reported duration is not a seekable timeline.
internal sealed class LiveVideo : Stream
{
    const int Packet = 188;
    const int Probe = 1024 * 1024;
    readonly byte[] window = new byte[40 * 1024 * 1024];
    readonly TaskCompletionSource<bool> ready = Signal();
    readonly TaskCompletionSource<bool> ended = Signal();
    long position, end, delivered;

    static TaskCompletionSource<bool> Signal() =>
        new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);

    internal Task Ready => ready.Task;
    internal Task Ended => ended.Task;
    internal long Delivered { get { lock (window) return delivered; } }

    internal LiveVideo(Stream input)
    {
        Task.Factory.StartNew(() => Pump(input), CancellationToken.None,
            TaskCreationOptions.LongRunning, TaskScheduler.Default);
    }

    void Pump(Stream input)
    {
        byte[] chunk = new byte[32768];
        try
        {
            int n;
            while ((n = input.Read(chunk, 0, chunk.Length)) > 0)
            {
                lock (window)
                {
                    if (Ended.IsCompleted) break;
                    int offset = (int)(end % window.Length);
                    int first = Math.Min(n, window.Length - offset);
                    Array.Copy(chunk, 0, window, offset, first);
                    Array.Copy(chunk, first, window, 0, n - first);
                    end += n;
                    if (end >= Length - Probe) break;
                    if (end >= 512 * 1024) ready.TrySetResult(true);
                    Monitor.PulseAll(window);
                }
            }
        }
        catch (IOException) { } // Encoder closed its anonymous pipe.
        finally
        {
            lock (window)
            {
                ended.TrySetResult(true);
                Monitor.PulseAll(window);
            }
        }
    }

    public override int Read(byte[] buffer, int offset, int count)
    {
        lock (window)
        {
            if (count == 0 || Ended.IsCompleted) return 0;
            long from = position;
            bool probe = from >= Length - Probe;
            if (probe)
            {
                from = end / Packet * Packet - (Length - position);
                count = (int)Math.Min(count, Length - position);
            }
            if (from < 0 || from > end + Probe) return 0;
            while (from >= end && !Ended.IsCompleted)
                if (!Monitor.Wait(window, 5000)) return 0;
            if (Ended.IsCompleted || from < end - window.Length) return 0;
            int n = (int)Math.Min(end - from, count);
            int start = (int)(from % window.Length);
            int first = Math.Min(n, window.Length - start);
            Array.Copy(window, start, buffer, offset, first);
            Array.Copy(window, 0, buffer, offset + first, n - first);
            position += n;
            if (!probe) delivered = Math.Max(delivered, position);
            return n;
        }
    }

    // Finite session ceiling, over seven hours at 7.5 Mbit/s. No file is created.
    public override long Length => Packet * 128L * 1024 * 1024;
    public override bool CanSeek => true;
    public override bool CanRead => true;
    public override bool CanWrite => false;
    public override long Position
    {
        get { lock (window) return position; }
        set
        {
            if (value < 0 || value > Length) throw new ArgumentOutOfRangeException(nameof(value));
            lock (window) position = value;
        }
    }

    public override long Seek(long value, SeekOrigin origin)
    {
        if (origin != SeekOrigin.Begin && origin != SeekOrigin.Current && origin != SeekOrigin.End)
            throw new ArgumentException(nameof(origin));
        lock (window)
            return Position = checked(value + (origin == SeekOrigin.Begin ? 0 :
                origin == SeekOrigin.Current ? position : Length));
    }

    public override void Flush() { }
    public override void SetLength(long value) => throw new NotSupportedException();
    public override void Write(byte[] data, int offset, int count) => throw new NotSupportedException();
}

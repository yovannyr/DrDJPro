using System;
using System.IO;
using System.Threading;
using System.Threading.Tasks;

// No network, TV, media player or external assemblies required.
internal static class LiveVideoTests
{
    sealed class Source : MemoryStream
    {
        internal readonly ManualResetEventSlim Finish = new ManualResetEventSlim();
        internal readonly ManualResetEventSlim Drained = new ManualResetEventSlim();
        public Source(byte[] data) : base(data) { }
        public override int Read(byte[] data, int offset, int count)
        {
            int n = base.Read(data, offset, count);
            if (n == 0) { Drained.Set(); Finish.Wait(); }
            return n;
        }
    }

    static void Check(bool ok)
    {
        if (!ok) throw new InvalidOperationException("Live stream invariant failed");
    }

    static void Main()
    {
        int boundary = 40 * 1024 * 1024;
        byte[] source = new byte[boundary + 12345];
        for (int i = 0; i < source.Length; i++) source[i] = (byte)(i % 251);
        using (var input = new Source(source))
        using (var video = new LiveVideo(input))
        {
            Check(input.Drained.Wait(5000) && video.Ready.IsCompleted);
            byte[] buf = new byte[376];
            Check(video.Read(buf, 0, buf.Length) == 0); // overwritten prefix
            video.Seek(-376, SeekOrigin.End);
            Check(video.Read(buf, 0, buf.Length) == buf.Length && video.Delivered == 0);
            for (int i = 0; i < buf.Length; i++)
                Check(buf[i] == source[source.Length / 188 * 188 - 376 + i]);
            video.Position = boundary - 20;
            Check(video.Read(buf, 0, buf.Length) == buf.Length);
            for (int i = 0; i < buf.Length; i++) Check(buf[i] == source[boundary - 20 + i]);
            Check(video.Delivered == boundary - 20 + buf.Length);
            video.Position = source.Length;
            var waiting = Task.Run(() => video.Read(buf, 0, buf.Length));
            input.Finish.Set();
            Check(waiting.Wait(2000) && waiting.Result == 0 && video.Ended.IsCompleted);
        }
    }
}

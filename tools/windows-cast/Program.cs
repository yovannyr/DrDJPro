using System;
using System.IO;
using System.Net;
using System.Threading.Tasks;
using System.Windows.Forms;
using Windows.Devices.Enumeration;
using Windows.Media.Casting;
using Windows.Media.Core;
using Windows.Media.Playback;

// RequestStartCastingAsync requires a UI thread. The process owns the message
// loop, never a desktop capture or the DJ application's audio device.
internal static class Program
{
    const string Upnp = "System.Devices.Aep.ProtocolId:=\"{0E261DE4-12F0-46E6-91BA-428607CCEF64}\"";
    const string Address = "System.Devices.Aep.DeviceAddress";
    const string Container = "System.Devices.Aep.ContainerId";

    [STAThread]
    static int Main(string[] args)
    {
        if (args.Length != 2 || !Guid.TryParseExact(args[0], "D", out Guid id)
            || !IPAddress.TryParse(args[1], out IPAddress peer)) return 2;

        int code = 1;
        using (var context = new ApplicationContext())
        {
            EventHandler start = null;
            start = async (s, e) =>
            {
                Application.Idle -= start;
                try { code = await Run(id, peer); }
                catch (Exception) { code = 4; }
                finally { context.ExitThread(); }
            };
            Application.Idle += start;
            Application.Run(context);
        }
        return code;
    }

    // LG exposes distinct UPnP and Miracast containers with the same friendly
    // name. Match the UPnP identity AND current IP, including delayed AEP updates.
    static async Task<bool> Match(Guid id, IPAddress peer)
    {
        string key = "DAFUPnPProvider#uuid:" + id.ToString("D");
        var found = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        var watcher = DeviceInformation.CreateWatcher(Upnp, new[] { Address, Container },
            DeviceInformationKind.AssociationEndpoint);
        DeviceInformation endpoint = null;
        Action check = () =>
        {
            if (endpoint != null && endpoint.Properties.TryGetValue(Container, out object guid)
                && Equals(guid, id) && endpoint.Properties.TryGetValue(Address, out object ip)
                && IPAddress.TryParse(ip as string, out IPAddress address))
                found.TrySetResult(peer.Equals(address));
        };
        watcher.Added += (w, d) =>
        {
            if (!key.Equals(d.Id, StringComparison.OrdinalIgnoreCase)) return;
            lock (found) { endpoint = d; check(); }
        };
        watcher.Updated += (w, update) =>
        {
            if (!key.Equals(update.Id, StringComparison.OrdinalIgnoreCase)) return;
            lock (found) { endpoint?.Update(update); check(); }
        };
        watcher.Start();
        try { return await Task.WhenAny(found.Task, Task.Delay(9000)) == found.Task && await found.Task; }
        finally { watcher.Stop(); }
    }

    static async Task<int> Run(Guid id, IPAddress peer)
    {
        using (var video = new LiveVideo(Console.OpenStandardInput()))
        using (var player = new MediaPlayer { AutoPlay = false, IsMuted = true })
        {
            if (await Task.WhenAny(video.Ready, video.Ended, Task.Delay(14000)) != video.Ready) return 3;
            var match = Match(id, peer);
            if (await Task.WhenAny(match, video.Ended) != match || !await match) return 2;
            var target = await CastingDevice.FromIdAsync(id.ToString("B").ToUpperInvariant());
            if (target == null || !Guid.TryParse(target.Id, out Guid actual) || actual != id) return 2;

            var opened = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
            player.MediaOpened += (s, e) => opened.TrySetResult(true);
            player.MediaFailed += (s, e) => opened.TrySetResult(false);
            using (var input = video.AsRandomAccessStream())
            using (var source = MediaSource.CreateFromStream(input, "video/mp2t"))
            {
                player.Source = source;
                if (await Task.WhenAny(opened.Task, video.Ended, Task.Delay(8000)) != opened.Task
                    || !await opened.Task || video.Ended.IsCompleted) return 3;
                using (var connection = target.CreateCastingConnection())
                    return await Cast(connection, player, video);
            }
        }
    }

    static async Task<int> Cast(CastingConnection connection, MediaPlayer player, LiveVideo video)
    {
        var failed = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        connection.ErrorOccurred += (s, e) => failed.TrySetResult(true);
        var output = Console.OpenStandardOutput();
        try
        {
            var start = connection.RequestStartCastingAsync(player.GetAsCastingSource()).AsTask();
            if (await Task.WhenAny(start, video.Ended, failed.Task) != start
                || await start != CastingConnectionErrorStatus.Succeeded || video.Ended.IsCompleted) return 4;
            player.Play();
            long last = video.Delivered;
            bool playing = false;
            while (!video.Ended.IsCompleted && !failed.Task.IsCompleted)
            {
                var state = connection.State;
                if (playing && state == CastingConnectionState.Disconnected) return 1;
                long current = video.Delivered;
                if (state == CastingConnectionState.Rendering && current > last)
                {
                    playing = true;
                    output.WriteByte((byte)'+');
                    output.Flush();
                }
                last = current;
                await Task.WhenAny(video.Ended, failed.Task, Task.Delay(500));
            }
            return video.Ended.IsCompleted ? 0 : 4;
        }
        finally
        {
            await Task.WhenAny(connection.DisconnectAsync().AsTask(), Task.Delay(1500));
        }
    }
}

// SwarmPatch: an updater that you embed in your program.
//
// Add this file to your project and put swarmpatch.dll (Linux: libswarmpatch.so, macOS:
// libswarmpatch.dylib) next to your program. For .NET Framework 4.5+, .NET 5+, Mono and Unity
// (including IL2CPP).
//
//     SwarmPatch.Start("my-app", "https://updates.example.com", "PUBLIC_KEY");
//     string text = SwarmPatch.Notice();            // returned once; show it to the user
//     SwarmPatch.SetSharing(false);                 // the sharing switch in your settings
//     string json = SwarmPatch.StatusJson();        // {"state":"downloading","downloaded":..,"total":..}
//     if (SwarmPatch.Ready && SwarmPatch.Restart()) // "Update now" button
//         Application.Exit();                       // is updated and reopened once it has closed
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class SwarmPatch
{
    const string L = "swarmpatch";
    const CallingConvention C = CallingConvention.Cdecl;

    [DllImport(L, CallingConvention = C)] static extern int swarmpatch_start(byte[] app, byte[] server, byte[] publicKey, byte[] dir);
    [DllImport(L, CallingConvention = C)] static extern IntPtr swarmpatch_status();
    [DllImport(L, CallingConvention = C)] static extern IntPtr swarmpatch_notice();
    [DllImport(L, CallingConvention = C)] static extern void swarmpatch_set_sharing(int on);
    [DllImport(L, CallingConvention = C)] static extern void swarmpatch_set_upload_limit(int kib);
    [DllImport(L, CallingConvention = C)] static extern int swarmpatch_ready();
    [DllImport(L, CallingConvention = C)] static extern int swarmpatch_restart();
    [DllImport(L, CallingConvention = C)] static extern void swarmpatch_stop();

    static bool loaded, registered;

    static byte[] Utf8(string s) { return s == null ? null : Encoding.UTF8.GetBytes(s + "\0"); }

    static string Text(IntPtr p)
    {
        if (p == IntPtr.Zero) return null;
        int n = 0;
        while (Marshal.ReadByte(p, n) != 0) n++;
        var b = new byte[n];
        Marshal.Copy(p, b, 0, n);
        return Encoding.UTF8.GetString(b);
    }

    /// <summary>
    /// Call this first. If a version is waiting to be installed, installs it and reopens the program.
    /// If this returns false, updates are off; the "error" field of StatusJson tells you why.
    /// </summary>
    public static bool Start(string app, string server, string publicKey, string dir = null)
    {
        try
        {
            bool started = swarmpatch_start(Utf8(app), Utf8(server), Utf8(publicKey), Utf8(dir)) != 0;
            loaded = true;
            if (started && !registered)
            {
                registered = true;
                AppDomain.CurrentDomain.ProcessExit += delegate { Stop(); };
            }
            return started;
        }
        catch (DllNotFoundException) { return false; }
        catch (BadImageFormatException) { return false; } // a 32-bit program can't load the 64-bit library
    }

    /// <summary>The sharing notice, which you have to show to the user; returned once per installation, then null.</summary>
    public static string Notice() { return loaded ? Text(swarmpatch_notice()) : null; }

    /// <summary>Turning sharing off stops uploads immediately; updates still arrive.</summary>
    public static void SetSharing(bool on) { if (loaded) swarmpatch_set_sharing(on ? 1 : 0); }

    /// <summary>KiB/s; 0 means no limit.</summary>
    public static void SetUploadLimit(int kib) { if (loaded) swarmpatch_set_upload_limit(kib); }

    public static string StatusJson() { return loaded ? Text(swarmpatch_status()) : "{\"state\":\"off\",\"error\":\"couldn't load the swarmpatch library\"}"; }

    public static bool Ready { get { return loaded && swarmpatch_ready() != 0; } }

    /// <summary>If this returns true, close the program; it is updated and reopened.</summary>
    public static bool Restart() { return loaded && swarmpatch_restart() != 0; }

    /// <summary>Called automatically when the program closes; in Unity, the component calls it.</summary>
    public static void Stop() { if (loaded) swarmpatch_stop(); }
}

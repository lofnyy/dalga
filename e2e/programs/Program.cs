using System;
using System.IO;
using System.Threading;

class Program
{
    static readonly string Folder = AppContext.BaseDirectory;
    static string Read(string name) { return File.ReadAllText(Path.Combine(Folder, name)).Trim(); }
    static void Write(string s) { File.AppendAllText(Path.Combine(Folder, "log.txt"), s + "\n"); }

    static void Main(string[] a)
    {
        string[] config = Read("config.txt").Split(' ');
        string version = Read("version.txt");
        bool running = SwarmPatch.Start(a[0], config[0], config[1]);
        Write("version " + version + " running " + (running ? 1 : 0) + " notice " + (SwarmPatch.Notice() != null ? 1 : 0));
        for (int i = 0; version == "1" && i < 400; i++)
        {
            if (SwarmPatch.Ready && SwarmPatch.Restart()) { Write("restart"); return; }
            Thread.Sleep(100);
        }
    }
}

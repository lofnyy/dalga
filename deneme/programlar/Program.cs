using System;
using System.IO;
using System.Threading;

class Program
{
    static readonly string Klasor = AppContext.BaseDirectory;
    static string Oku(string ad) { return File.ReadAllText(Path.Combine(Klasor, ad)).Trim(); }
    static void Yaz(string s) { File.AppendAllText(Path.Combine(Klasor, "log.txt"), s + "\n"); }

    static void Main(string[] a)
    {
        string[] ayar = Oku("ayar.txt").Split(' ');
        string surum = Oku("surum.txt");
        bool acik = Dalga.Baslat(a[0], ayar[0], ayar[1]);
        Yaz("surum " + surum + " calisiyor " + (acik ? 1 : 0) + " bildirim " + (Dalga.Bildirim() != null ? 1 : 0));
        for (int i = 0; surum == "1" && i < 400; i++)
        {
            if (Dalga.Hazir && Dalga.YenidenBaslat()) { Yaz("yeniden baslat"); return; }
            Thread.Sleep(100);
        }
    }
}

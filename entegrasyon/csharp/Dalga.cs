// Dalga: programınızın içine gömülen güncelleyici.
//
// Bu dosyayı projenize ekleyin, dalga.dll'i (Linux: libdalga.so, macOS: libdalga.dylib)
// programınızın yanına koyun. .NET Framework 4.5+, .NET 5+, Mono ve Unity (IL2CPP dahil).
//
//     Dalga.Baslat("programim", "https://guncelle.ornek.com", "ACIK_ANAHTAR");
//     var metin = Dalga.Bildirim();              // bir kez dolu döner; kullanıcıya gösterin
//     Dalga.Paylasim(false);                     // ayarlardaki paylaşım düğmesi
//     string json = Dalga.DurumJson();           // {"durum":"iniyor","inen":..,"toplam":..}
//     if (Dalga.Hazir && Dalga.YenidenBaslat())  // "Şimdi güncelle" düğmesi
//         Application.Exit();                    // kapanınca kurulur ve yeniden açılır
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class Dalga
{
    const string K = "dalga";
    const CallingConvention C = CallingConvention.Cdecl;

    [DllImport(K, CallingConvention = C)] static extern int dalga_baslat(byte[] uygulama, byte[] sunucu, byte[] anahtar, byte[] klasor);
    [DllImport(K, CallingConvention = C)] static extern IntPtr dalga_durum();
    [DllImport(K, CallingConvention = C)] static extern IntPtr dalga_bildirim();
    [DllImport(K, CallingConvention = C)] static extern void dalga_paylasim(int acik);
    [DllImport(K, CallingConvention = C)] static extern void dalga_yukleme_siniri(int kib);
    [DllImport(K, CallingConvention = C)] static extern int dalga_hazir();
    [DllImport(K, CallingConvention = C)] static extern int dalga_yeniden_baslat();
    [DllImport(K, CallingConvention = C)] static extern void dalga_kapat();

    static bool yuklu, kayitli;

    static byte[] Utf8(string s) { return s == null ? null : Encoding.UTF8.GetBytes(s + "\0"); }

    static string Metin(IntPtr p)
    {
        if (p == IntPtr.Zero) return null;
        int n = 0;
        while (Marshal.ReadByte(p, n) != 0) n++;
        var b = new byte[n];
        Marshal.Copy(p, b, 0, n);
        return Encoding.UTF8.GetString(b);
    }

    /// <summary>
    /// Programın en başında çağırın. Kurulmayı bekleyen sürüm varsa kurar ve programı yeniden açar.
    /// false dönerse güncelleme kapalıdır; nedeni DurumJson içindeki "hata" alanındadır.
    /// </summary>
    public static bool Baslat(string uygulama, string sunucu, string anahtar, string klasor = null)
    {
        try
        {
            bool acildi = dalga_baslat(Utf8(uygulama), Utf8(sunucu), Utf8(anahtar), Utf8(klasor)) != 0;
            yuklu = true;
            if (acildi && !kayitli)
            {
                kayitli = true;
                AppDomain.CurrentDomain.ProcessExit += delegate { Kapat(); };
            }
            return acildi;
        }
        catch (DllNotFoundException) { return false; }
        catch (BadImageFormatException) { return false; } // 32/64 bit uyuşmuyor
    }

    /// <summary>Kullanıcıya göstermeniz gereken paylaşım bilgisi; her kurulumda bir kez dolu, sonra null.</summary>
    public static string Bildirim() { return yuklu ? Metin(dalga_bildirim()) : null; }

    /// <summary>Kapatınca başkalarına yükleme hemen durur; güncellemeler yine gelir.</summary>
    public static void Paylasim(bool acik) { if (yuklu) dalga_paylasim(acik ? 1 : 0); }

    /// <summary>KiB/sn; 0 sınırsız.</summary>
    public static void YuklemeSiniri(int kib) { if (yuklu) dalga_yukleme_siniri(kib); }

    public static string DurumJson() { return yuklu ? Metin(dalga_durum()) : "{\"durum\":\"kapali\",\"hata\":\"dalga kütüphanesi yüklenemedi\"}"; }

    public static bool Hazir { get { return yuklu && dalga_hazir() != 0; } }

    /// <summary>true dönerse programı kapatın; güncelleme kurulur ve program yeniden açılır.</summary>
    public static bool YenidenBaslat() { return yuklu && dalga_yeniden_baslat() != 0; }

    /// <summary>Program kapanırken kendiliğinden çağrılır; Unity'de bileşen çağırır.</summary>
    public static void Kapat() { if (yuklu) dalga_kapat(); }
}

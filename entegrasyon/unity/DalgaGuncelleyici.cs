using System;
using System.IO;
using UnityEngine;

/// <summary>
/// Dalga güncelleyicinin Unity bileşeni: ilk sahnedeki bir nesneye ekleyip üç alanı doldurun.
/// Windows, Linux ve macOS oyunlarında (Mono ve IL2CPP) çalışır; editörde hiçbir şey yapmaz.
/// </summary>
[AddComponentMenu("Dalga Güncelleyici")]
[DefaultExecutionOrder(-32000)]
public class DalgaGuncelleyici : MonoBehaviour
{
    [Serializable]
    public class Durum
    {
        /// <summary>kapali, kontrol, guncel, bekliyor, iniyor, hazir ya da hata</summary>
        public string durum = "kapali";
        public string surum, yeni_surum, notlar, bildirim, hata;
        public bool acil, paylasim;
        public long inen, toplam, sunucudan, kullanicilardan, gonderilen;
        public int bagli;

        public float Oran => toplam > 0 ? (float)inen / toplam : 0f;
    }

    [Tooltip("Yayınlarken --uygulama ile verdiğiniz ad")]
    public string uygulama;
    [Tooltip("Güncelleme sunucunuz, ör. https://guncelle.ornek.com")]
    public string sunucu;
    [Tooltip("\"dalga-yayinci anahtar\" komutunun yazdığı açık anahtar")]
    public string acikAnahtar;

    /// <summary>Durum değişince (indirme ilerledikçe de) çağrılır.</summary>
    public event Action<Durum> DurumDegisti;

    /// <summary>
    /// Oyuncuya bir kez göstermeniz gereken paylaşım bilgisi. Buna abone olmazsanız kimsenin
    /// internetinden dosya gönderilmez, yani bütün indirmeler sunucunuzdan yapılır.
    /// </summary>
    public event Action<string> PaylasimBildirimi;

    public Durum Son { get; private set; } = new Durum();
    public bool GuncellemeHazir => Dalga.Hazir;

    string sonMetin;
    float sonraki;

    void Start()
    {
        DontDestroyOnLoad(gameObject);
        if (Application.isEditor) { enabled = false; return; }
        if (!Dalga.Baslat(uygulama, sunucu, acikAnahtar, Path.GetDirectoryName(Application.dataPath)))
            Debug.LogWarning("Dalga: güncelleme kapalı: " + Dalga.DurumJson());
        Application.quitting += Dalga.Kapat;
    }

    void Update()
    {
        if (Time.unscaledTime < sonraki) return;
        sonraki = Time.unscaledTime + 0.5f;
        if (PaylasimBildirimi != null)
        {
            string bilgi = Dalga.Bildirim();
            if (bilgi != null) PaylasimBildirimi(bilgi);
        }
        string metin = Dalga.DurumJson();
        if (metin == sonMetin) return;
        sonMetin = metin;
        Son = JsonUtility.FromJson<Durum>(metin);
        DurumDegisti?.Invoke(Son);
    }

    /// <summary>Ayarlardaki paylaşım düğmesi: kapatınca yükleme hemen durur, güncellemeler yine gelir.</summary>
    public void PaylasimAyarla(bool acik) { Dalga.Paylasim(acik); }

    /// <summary>"Şimdi güncelle" düğmesi: oyunu kapatır, güncellemeyi kurar ve yeniden açar.</summary>
    public void YenidenBaslat() { if (Dalga.YenidenBaslat()) Application.Quit(); }
}

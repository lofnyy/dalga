using System;
using System.IO;
using UnityEngine;

/// <summary>
/// Dalga güncelleyicinin oyun içi yüzü. Oyunu "dalga.exe play" açar; bu bileşen yalnızca
/// .dalga klasöründeki dosyaları okuyup yazar. Bu yüzden Mono ve IL2CPP'de aynı çalışır.
/// </summary>
public class DalgaGuncelleyici : MonoBehaviour
{
    [Serializable]
    public class Durum
    {
        // up_to_date, update_found, waiting, progress, ready, applied, error
        public string @event;
        public string version, notes, message;
        public bool critical;
        public long done, total, from_server, from_peers, via_relay;
        public int peers;

        public float Oran => total > 0 ? (float)done / total : 0f;
    }

    [Serializable] class Dosya { public Durum status; public bool share; public string sharing_notice; }
    [Serializable] class Ayar { public bool share; public bool notice_seen; }

    /// <summary>Durum değişince çağrılır (indirme ilerlemesi dahil).</summary>
    public event Action<Durum> DurumDegisti;

    /// <summary>
    /// Kullanıcıya gösterilmesi gereken paylaşım bilgisi. Pencerede "Tamam" için
    /// PaylasimAyarla(true), "Kapat" için PaylasimAyarla(false) çağırın.
    /// </summary>
    public event Action<string> PaylasimBildirimi;

    public Durum Son { get; private set; }
    public bool PaylasimAcik { get; private set; } = true;
    public bool GuncellemeHazir => Son != null && Son.@event == "ready";

    string klasor, sonMetin;
    float sonraki;
    bool bildirildi;

    void Awake()
    {
        DontDestroyOnLoad(gameObject);
        klasor = Path.Combine(Path.GetDirectoryName(Application.dataPath) ?? ".", ".dalga");
        // Oyun dalga olmadan açıldıysa (ör. editörde) yapılacak iş yok.
        if (Application.isEditor || !Directory.Exists(klasor)) enabled = false;
    }

    void Update()
    {
        if (Time.unscaledTime < sonraki) return;
        sonraki = Time.unscaledTime + 0.5f;
        try
        {
            string metin = File.ReadAllText(Path.Combine(klasor, "status.json"));
            if (metin == sonMetin) return;
            var d = JsonUtility.FromJson<Dosya>(metin);
            sonMetin = metin;
            Son = d.status;
            PaylasimAcik = d.share;
            if (!bildirildi && !string.IsNullOrEmpty(d.sharing_notice) && PaylasimBildirimi != null)
            {
                bildirildi = true;
                PaylasimBildirimi.Invoke(d.sharing_notice);
            }
            DurumDegisti?.Invoke(Son);
        }
        catch (IOException) { /* dosya henüz yok ya da o anda yazılıyor */ }
        catch (ArgumentException) { /* yarım okundu; birazdan yeniden denenir */ }
    }

    /// <summary>Yüklemeyi açar veya kapatır; bildirimi de görülmüş sayar.</summary>
    public void PaylasimAyarla(bool acik)
    {
        PaylasimAcik = acik;
        if (!Directory.Exists(klasor)) return;
        string hedef = Path.Combine(klasor, "settings.json"), gecici = hedef + ".yeni";
        File.WriteAllText(gecici, JsonUtility.ToJson(new Ayar { share = acik, notice_seen = true }));
        if (File.Exists(hedef)) File.Replace(gecici, hedef, null); else File.Move(gecici, hedef);
    }

    /// <summary>Hazır güncellemeyi hemen kurmak için oyunu kapatıp yeniden açar.</summary>
    public void YenidenBaslat()
    {
        if (Directory.Exists(klasor)) File.WriteAllText(Path.Combine(klasor, "restart"), "");
        Application.Quit();
    }
}

# Yayınlama ve sunucu

Buradaki her şey yalnızca sizi ilgilendirir. `dalga-yayinci` uygulamasını ve gizli anahtarı kullanıcılara vermeyin.

## Önce kendi bilgisayarınızda deneyin

Sunucunuz olmadan her şeyi deneyebilirsiniz. Programınıza sunucu adresi olarak `http://127.0.0.1:8787` yazın, sonra:

```
dalga-yayinci anahtar
dalga-yayinci yayinla ./Derleme --uygulama programim --surum 1.0.0
dalga-yayinci sunucu
```

`Derleme` klasörünü başka bir yere kopyalayıp programı oradan açın: o kopya, kullanıcınızın bilgisayarıdır. Sonra programınızda bir
şeyi değiştirip aynı klasörü `--surum 1.1.0` ile yeniden yayınlayın. Açık duran kopya birkaç saniye içinde yeni sürümü indirir.

## Anahtar

`dalga-yayinci anahtar` komutunu bir kez çalıştırırsınız. Açık anahtarı programınızın koduna yazarsınız. `dalga.secret` dosyası
sürümlerinizi imzalar:

- **Yedekleyin.** Kaybederseniz kurulu programlara bir daha güncelleme gönderemezsiniz.
- **Sunucuya koymayın.** Sunucunuz ele geçirilse bile kimse kullanıcılarınıza sahte sürüm kurduramaz.

## Yayınlama

```
dalga-yayinci yayinla ./Derleme --uygulama programim --surum 1.1.0 --notlar "Hata düzeltmeleri"
```

Klasör, kullanıcıya vereceğiniz klasördür; kaynak kodunuzun durduğu klasörü değil, bir kopyasını yayınlayın.

Komut iki iş yapar: sürümü `data/releases` içine hazırlar ve klasöre `dalga.surum` dosyasını koyar. Programı ilk kez indirecek
kişilere **bu dosyayla birlikte** verin; program hangi sürümde olduğunu ondan anlar.

| Seçenek | Ne işe yarar? |
|---|---|
| `--notlar "..."` | Programınızda gösterebileceğiniz sürüm notu |
| `--acil` | Güvenlik düzeltmesi gibi beklemeyecek sürümler: herkes sırasını beklemeden sunucudan da indirebilir |
| `--koru ayarlar.ini` | Kullanıcının değiştirdiği dosya; varsa üzerine yazılmaz. Birden çok kez yazılabilir. |
| `--calistirilabilir program` | Linux ya da macOS programını Windows'ta yayınlıyorsanız çalıştırılabilir olacak dosya |
| `--anahtar`, `--cikti` | Gizli anahtarın yeri ve sürümlerin yazılacağı klasör |

Bilmeniz gerekenler:

- Her işletim sistemi için ayrı uygulama adı kullanın, ör. `programim-windows` ve `programim-linux`.
- Programın dosya adını sürümler arasında değiştirmeyin.
- `.git`, `__pycache__`, `.dalga` ve Unity'nin "dağıtmayın" dediği klasörler kendiliğinden dışarıda kalır.
- Yeni sürümde artık olmayan dosyalar kullanıcıda silinir. Listede hiç bulunmamış dosyalara dokunulmaz.

## Sunucu kurma

Hep açık duran, internetten ulaşılabilen bir bilgisayar gerekir; küçük bir Linux sunucusu (VPS) yeter. Aşağıdakiler
`guncelle.ornek.com` adresini sunucunuza yönlendirdiğinizi varsayar.

**1. Dosyaları kopyalayın.** Sunucuda `dalga` adlı bir kullanıcı ve `/opt/dalga` klasörü açın; içine `linux-x64/dalga-yayinci`
dosyasını koyup çalıştırılabilir yapın (`chmod +x`).

**2. Hep çalışsın.** `/etc/systemd/system/dalga.service`:

```ini
[Unit]
Description=Dalga güncelleme sunucusu
Wants=network-online.target
After=network-online.target

[Service]
User=dalga
WorkingDirectory=/opt/dalga
ExecStart=/opt/dalga/dalga-yayinci sunucu
Restart=always
LimitNOFILE=100000

[Install]
WantedBy=multi-user.target
```

```
sudo systemctl enable --now dalga
```

**3. HTTPS.** [Caddy](https://caddyserver.com) sertifikayı kendisi alır. `/etc/caddy/Caddyfile`:

```
guncelle.ornek.com {
    reverse_proxy 127.0.0.1:8787
}
```

**4. Sürümü gönderin.** Önce parçalar, sonra listeler; böylece kimse yarım kopyalanmış bir sürümü görmez. Sunucuyu yeniden
başlatmak gerekmez.

```
scp -r data/releases/programim/chunks    dalga@guncelle.ornek.com:/opt/dalga/data/releases/programim/
scp -r data/releases/programim/manifests dalga@guncelle.ornek.com:/opt/dalga/data/releases/programim/
```

İlk seferde sunucuda `data/releases/programim` klasörünü açmanız gerekir.

**5. Yayılmayı izleyin.**

```
$ dalga-yayinci durum programim          (örnek)
sıra 2: 412/1280 kullanıcı güncel, 655 çevrimiçi
sunucudan 1930.4 MB, kullanıcılardan 21422.8 MB (%92 tasarruf)
```

## Sunucu ayarları

| Seçenek | Başlangıç | Anlamı |
|---|---|---|
| `--dinle` | `127.0.0.1:8787` | Dinlenecek adres |
| `--veri` | `data` | Sürümlerin ve kayıtların klasörü |
| `--ilk-yuzde` | `5` | Paylaşan kullanıcıların yüzde kaçı yeni sürümü ilk olarak sunucudan indirsin |
| `--ilk-en-az` | `3` | İlk grubun en küçük boyu |
| `--paylasim-agirligi` | `2` | Paylaşılan her GB kaç çevrimiçi saate eşit sayılsın |
| `--yavas-bekleme` | `120` | Kullanıcılardan indirmesi yavaş kalana kaç saniye sonra sunucu açılsın |
| `--en-cok-kurtarma` | `50` | İlk grup dışında aynı anda en fazla kaç kişiye sunucu açılsın |
| `--en-cok-bekleme` | `1800` | Hiç paylaşan yoksa kaç saniye bekleyene sunucu açılsın |
| `--yoklama`, `--indirirken-yoklama` | `60`, `10` | Programların sunucuya haber verme aralığı (saniye) |
| `--stun` | Cloudflare ve Google | Kullanıcıların internetten görünen adreslerini öğrendiği sunucular |

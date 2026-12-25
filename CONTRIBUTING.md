# Katkıda bulunma

Hata bildirimi, yeni dil bağlantısı ve düzeltmeler memnuniyetle karşılanır. Büyük bir değişiklikten önce lütfen bir
[konu açın](https://github.com/lofnyy/dalga/issues); aynı işi iki kişi yapmasın.

## Hata bildirirken

İşletim sistemini, programın dilini, Dalga sürümünü ve `durum`'un döndürdüğü metni yazın. Güvenlik açığı
bulduysanız ayrıntı vermeden bir konu açın; ayrıntıları özel bir güvenlik kaydında konuşalım.

## Derleme ve testler

[Rust](https://rustup.rs) gerekir. Windows'ta betikler için Git Bash kullanın.

| Komut | Ne yapar? |
|---|---|
| `cargo test --workspace` | Birim, uçtan uca ve benzetilmiş internet testleri; gerçek bir programı kapatıp yeni sürümüyle açar |
| `bash araclar/derle.sh ikili` | Dağıtılacak kütüphaneyi ve `dalga-yayinci`'yi `ikili` klasörüne koyar |
| `bash deneme/programlar.sh ikili` | Python, PyInstaller, Node.js, C ve C# programlarını gerçekten güncelletir; bilgisayarda olmayan dilleri atlar |
| Actions → *internet* | Sunucuyu ve beş kullanıcıyı ayrı makinelerde, gerçek internet üzerinden dener |

Her gönderim Windows, Linux ve Intel işlemcili Mac'te, her sürüm ayrıca Apple işlemcili Mac'te denenir.

## Yazım

- Açıklamalar ve belgeler Türkçe, kod içindeki adlar İngilizcedir. Programcının gördüğü işlev adları Türkçedir ve özel harf
  içermez.
- Yeni bir işlev önce `crates/dalga/src/capi.rs` ile `entegrasyon/c/dalga.h`'ye, sonra diğer dillere eklenir.
- Kurulum koduna (`apply.rs`) dokunan her değişiklik, kurulumu her adımda yarıda kesen testten geçmelidir.

## Yeni sürüm çıkarma

`Cargo.toml` ve `entegrasyon/unity/package.json` içindeki sürümü değiştirin, `CHANGELOG.md`'ye bölümünü ekleyin, sonra
`v<sürüm>` etiketini gönderin. Bütün denemeler geçerse GitHub Actions dosyaları hazırlayıp Releases sayfasına koyar. Bir iş
"not acquired by Runner" diye düşerse boş makine bulunamamıştır; Actions sayfasında *Re-run failed jobs* düğmesine basın.

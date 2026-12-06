# DuoEar

Bilgisayar sesini kablolu kulaklığa ve Bluetooth işitme cihazına aynı anda, eşitlenmiş olarak çalar. Arka uç kitaplığı (`duoear`), konsol arayüzü (`duoear-cli`) ve tepsi arayüzü (`duoear`, Windows 11 ve macOS) var.

## Nasıl çalışır

1. Windows sesi kullanılmayan bir "yutak" çıkışa gider (varsayılan: Realtek Digital Output).
2. DuoEar o çıkışı yakalar ve iki cihaza çalar: A = kablolu (sağ kulak), B = Bluetooth (sol kulak).
3. Bluetooth geç çaldığı için kablolu taraf ayarlanan süre kadar bekletilir.

## Deneme

1. İşitme cihazını bağla, EarPods'u tak.
2. Windows ses ayarlarında çıkış cihazını **Realtek Digital Output** yap (ya da `--manage-default` ile bunu DuoEar'a yaptır, aşağıya bak).
3. `target\release\duoear-cli.exe` çalıştır.
4. `T` ile test tıkını aç. İki kulakta tek tık duyana kadar `Sağ ok` ile gecikmeyi artır (ince ayar: `Yukarı/Aşağı`).
5. `M` ile mono/stereo dene. `Q` ile çık; ayar `%APPDATA%\duoear\settings.txt` dosyasına kaydedilir.
6. İşin bitince Windows çıkışını eski cihaza geri al.

Tuşlar: `Sol/Sağ` ∓5 ms, `Aşağı/Yukarı` ∓1 ms, `[ ]` kablolu ses, `; '` Bluetooth ses.

Seçenekler: `--list` cihazları gösterir; `--src`, `--a`, `--b` cihaz adının bir parçasıyla seçim yapar (kayıtlı ayardan önceliklidir, kaydedilmez); `--tick` tıkı açık başlatır; `--seconds N` N saniye çalışıp çıkar; `--manage-default` / `--no-manage-default` Windows varsayılan çıkışının yönetimini açar/kapatır.

## Tepsi uygulaması (`duoear`)

`target\release\duoear.exe` çalıştırılır: küçük bir pencere ve sistem tepsisi simgesi açılır. Pencerenin X düğmesi tepsiye gizler; kapatmak için tepsi simgesine sağ tıkla, **Çıkış**. Simgeye sol tık pencereyi açıp kapatır.

- Açma/kapama anahtarı kapalıyken DuoEar hiçbir şeyi değiştirmez: Windows sesi normal çalışır. Açıkken yutak varsayılan çıkış olur (ayarlardan kapatılabilir) ve çıkışta geri verilir.
- Kısayollar pencere gizliyken de çalışır: `Ctrl+Alt+Shift` + `Sağ/Sol` ±5 ms, `Yukarı/Aşağı` ±1 ms, `T` test tıkı, `D` aç/kapat.
- Ayarlar bölümünde "Windows ile birlikte başlat" seçilirse program oturum açılışında gizli (`--minimized`) başlar.
- İkinci kez başlatılırsa yeni ses oturumu açılmaz; çalışan uygulamanın penceresi öne gelir.
- Hata ayıklama: `--log` olay günlüğünü `%APPDATA%\duoear\duoear-gui.log` dosyasına yazar, `--exit-after N` N saniye sonra normal çıkış yolundan kapanır.
- Tepsi arayüzü, ayar dosyasında `manage_default_device` yoksa Windows varsayılan çıkış yönetimini açık başlatır; konsol arayüzünde varsayılan kapalıdır.

## Cihaz takılıp çıkarsa

- Başlarken A ya da B bağlı olmak zorunda değil. Eksik cihaz "bağlı değil" görünür ve geri geldiğinde kendiliğinden çalmaya başlar (cihazlar yaklaşık saniyede bir taranır, akış hataları taramayı hemen tetikler).
- B yokken A hiç ek gecikme olmadan (yalnız 20 ms tampon) çalar; B dönünce ayarlı gecikme geri gelir. A yokken B de gecikmesiz çalar.
- Yutak cihaz yoksa hata görünür ve bulunana kadar denenir.

## Windows varsayılan çıkış yönetimi

`--manage-default` (ya da ayar dosyasında `manage_default_device=true`) ile DuoEar başlarken yutağı Konsol ve Multimedya rolleri için varsayılan çıkış yapar, çıkarken eski varsayılanı geri verir (yalnız varsayılan hâlâ yutaksa; sen arada başka bir cihaz seçtiysen dokunmaz). İletişim rolü değişmez.

- Eski cihazın kimliği, değiştirmeden önce `%APPDATA%\duoear\default_device.txt` dosyasına yazılır, geri verince silinir. Program çöküp varsayılan yutakta kalırsa, sonraki başlatma bu kayıttan geri verir.
- Windows'un varsayılan cihazı ayarlamak için herkese açık bir API'si yoktur; belgelenmemiş `IPolicyConfig` COM arayüzü kullanılır. Windows güncellemesiyle bozulursa hata durum satırında görünür, ses akışı etkilenmez.
- Yutak varsayılan olunca klavyedeki ses tuşları ve sessiz tuşu yutağın ses düzeyini değiştirir. Windows'ta yutağın yakalaması düzey değişimini zaten yansıtır, sessiz tuşunu yansıtmaz; DuoEar sessiz durumunu okuyup iki çıkışı da susturur.

## Ayar dosyası

`%APPDATA%\duoear\settings.txt` (anahtar=değer satırları). Eski dört anahtar (`offset_ms`, `mono`, `vol_a`, `vol_b`) aynen geçerlidir; yeni anahtarlar: `device_src`, `device_a`, `device_b` (cihaz adı parçaları; boş `device_b` "BT cihazı yok" demektir), `manage_default_device` ve `enabled` (tepsi arayüzünün açık/kapalı durumu; konsol arayüzü yok sayar ama korur). Bilinmeyen ya da bozuk satırlar yok sayılır.

## macOS

macOS'ta yutak olarak ücretsiz sanal ses cihazı BlackHole 2ch kullanılır. BlackHole hem çıkış hem giriş cihazı olarak görünür; ona çalınan ses giriş tarafından yakalanır.

1. `brew install blackhole-2ch` ile kur. Cihazın görünmesi için ses servisini yeniden başlat ya da bilgisayarı yeniden başlat.
2. İşitme cihazını bağla, kablolu kulaklığı tak.
3. Sistem ayarlarında (Ses) çıkış cihazını **BlackHole 2ch** yap.
4. `cargo run --release --bin duoear-cli` çalıştır. Tuşlar yukarıdakiyle aynıdır (`T` test tıkı, `Sol/Sağ` gecikme, `M` mono/stereo, `Q` çıkış).
5. İşin bitince macOS çıkışını eski cihaza geri al.

Notlar:

- İlk çalıştırmada macOS, terminal için mikrofon izni sorar (BlackHole'dan yakalama "giriş" sayılır). İzin vermezsen ses yakalanmaz.
- BlackHole çıkış olduğu sürece klavyedeki ses tuşları çalışmaz; sesi DuoEar'ın kendi tuşlarıyla ayarla (`[ ]` kablolu, `; '` Bluetooth).
- Kablolu cihazın varsayılan adı `External Headphones` (Mac'in kulaklık girişi). Başka bir cihaz kullanacaksan `--a` ile adının bir parçasını ver, adları `--list` gösterir: `cargo run --release --bin duoear-cli -- --a "USB"`.
- `--list` macOS'ta hem çıkış hem giriş cihazlarını gösterir; BlackHole'u iki listede de görmelisin.
- Ayar `~/Library/Application Support/duoear/settings.txt` dosyasına kaydedilir.

## Derleme

Windows: Rust GNU araç zinciri (`stable-x86_64-pc-windows-gnu`) ve PATH'te MinGW `dlltool` gerekir (winget: `BrechtSanders.WinLibs.POSIX.UCRT`). macOS: normal Rust (`rustup`) yeterli.

```
cargo test
cargo build --release
```

Çıktılar `target/release/duoear` (tepsi arayüzü), `target/release/duoear-cli` (konsol arayüzü) ve `duoear` kitaplığıdır. Kitaplığın girişi `duoear::Session`: kendi ses iş parçacığını yönetir, `ctl()` ile canlı denetimleri, `status()` ile cihaz durumlarını verir, `set_devices(...)` ile cihazları çalışırken değiştirir.

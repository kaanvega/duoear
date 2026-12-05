# DuoEar

Bilgisayar sesini kablolu kulaklığa ve Bluetooth işitme cihazına aynı anda, eşitlenmiş olarak çalar. Şu an konsol prototipi (Windows 11 ve macOS).

## Nasıl çalışır

1. Windows sesi kullanılmayan bir "yutak" çıkışa gider (varsayılan: Realtek Digital Output).
2. DuoEar o çıkışı yakalar ve iki cihaza çalar: A = kablolu (sağ kulak), B = Bluetooth (sol kulak).
3. Bluetooth geç çaldığı için kablolu taraf ayarlanan süre kadar bekletilir.

## Deneme

1. İşitme cihazını bağla, EarPods'u tak.
2. Windows ses ayarlarında çıkış cihazını **Realtek Digital Output** yap.
3. `target\release\duoear.exe` çalıştır.
4. `T` ile test tıkını aç. İki kulakta tek tık duyana kadar `Sağ ok` ile gecikmeyi artır (ince ayar: `Yukarı/Aşağı`).
5. `M` ile mono/stereo dene. `Q` ile çık; ayar `%APPDATA%\duoear\settings.txt` dosyasına kaydedilir.
6. İşin bitince Windows çıkışını eski cihaza geri al.

Tuşlar: `Sol/Sağ` ∓5 ms, `Aşağı/Yukarı` ∓1 ms, `[ ]` kablolu ses, `; '` Bluetooth ses.

Seçenekler: `--list` cihazları gösterir; `--src`, `--a`, `--b` cihaz adının bir parçasıyla seçim yapar; `--tick` tıkı açık başlatır; `--seconds N` N saniye çalışıp çıkar.

## macOS

macOS'ta yutak olarak ücretsiz sanal ses cihazı BlackHole 2ch kullanılır. BlackHole hem çıkış hem giriş cihazı olarak görünür; ona çalınan ses giriş tarafından yakalanır.

1. `brew install blackhole-2ch` ile kur. Cihazın görünmesi için ses servisini yeniden başlat ya da bilgisayarı yeniden başlat.
2. İşitme cihazını bağla, kablolu kulaklığı tak.
3. Sistem ayarlarında (Ses) çıkış cihazını **BlackHole 2ch** yap.
4. `cargo run --release` çalıştır. Tuşlar yukarıdakiyle aynıdır (`T` test tıkı, `Sol/Sağ` gecikme, `M` mono/stereo, `Q` çıkış).
5. İşin bitince macOS çıkışını eski cihaza geri al.

Notlar:

- İlk çalıştırmada macOS, terminal için mikrofon izni sorar (BlackHole'dan yakalama "giriş" sayılır). İzin vermezsen ses yakalanmaz.
- BlackHole çıkış olduğu sürece klavyedeki ses tuşları çalışmaz; sesi DuoEar'ın kendi tuşlarıyla ayarla (`[ ]` kablolu, `; '` Bluetooth).
- Kablolu cihazın varsayılan adı `External Headphones` (Mac'in kulaklık girişi). Başka bir cihaz kullanacaksan `--a` ile adının bir parçasını ver, adları `--list` gösterir: `cargo run --release -- --a "USB"`.
- `--list` macOS'ta hem çıkış hem giriş cihazlarını gösterir; BlackHole'u iki listede de görmelisin.
- Ayar `~/Library/Application Support/duoear/settings.txt` dosyasına kaydedilir.

## Derleme

Windows: Rust GNU araç zinciri (`stable-x86_64-pc-windows-gnu`) ve PATH'te MinGW `dlltool` gerekir (winget: `BrechtSanders.WinLibs.POSIX.UCRT`). macOS: normal Rust (`rustup`) yeterli.

```
cargo test
cargo build --release
```

# DuoEar

Bilgisayar sesini kablolu kulaklığa ve Bluetooth işitme cihazına aynı anda, eşitlenmiş olarak çalar. Şu an konsol prototipi (Windows 11).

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

## Derleme

Rust GNU araç zinciri (`stable-x86_64-pc-windows-gnu`) ve PATH'te MinGW `dlltool` gerekir (winget: `BrechtSanders.WinLibs.POSIX.UCRT`).

```
cargo test
cargo build --release
```

# DuoEar

**Bir kulağında kablolu kulaklık, öbüründe Bluetooth işitme cihazı: bilgisayarın sesi ikisinde aynı anda.**

[English](README.md) &nbsp;·&nbsp; [Teknik ayrıntılar (İngilizce)](docs/details.md)

<p align="center">
  <img src="docs/tr/main.gif" width="420" alt="DuoEar çalışırken: kadran 0'dan 180 ms'ye dönüyor, kilit tuşu bir ışık turuyla kapanıyor, kanal tuşu stereoya geçiyor ve sol kulağın sesi açılıyor">
</p>

<p align="center">
  <a href="https://github.com/kaanvega/duoear/releases/latest"><b>Windows 11 için indir</b></a>
</p>

Bir kulağında işitme cihazı varsa ve öbürüyle iyi duyuyorsan Windows seni seçim yapmaya zorlar: ses ya cihaza gider ya kulaklığa. İkisine birden çaldığında da Bluetooth geç kalır ve her şeyi iki kez duyarsın. DuoEar ikisine birden çalar, kablolu tarafı da Bluetooth yetişene kadar bekletir.

## Cihazı kulağına sürükle

<p align="center">
  <img src="docs/tr/setup.gif" width="420" alt="Kurulum: işitme cihazı çizili kafanın sol kulağına, EarPods sağ kulağına sürükleniyor, kafa her kulağa dönüyor ve Kaydet yanıyor">
</p>

DuoEar ilk açılışta her kulağında ne olduğunu sorar. Profiller cihazları, gecikmeleri ve ses düzeyleriyle birlikte hatırlar.

## Olan biteni haber verir

<p align="center">
  <img src="docs/tr/card.gif" width="360" alt="Tepsinin üstünde küçük bir kart: sol kulak kopuyor, yeniden bağlanıyor ve gecikme 200 ms oluyor">
</p>

DuoEar sistem tepsisinde yaşar. Pencere kapalıyken bir şey değişirse küçük bir kart çıkıp haber verir ve kendiliğinden gider. Simge sesle birlikte oynar, kopan işitme cihazını sarı halkayla gösterir.

## Neler yapar

- **Gecikmeyi kulağınla ayarlarsın.** Test tıkını aç, iki tık tek tık olana kadar kadranı çevir.
- **Bütün ayarlar bir bakışta görünür.** Her tuşun çevresindeki ışık onun değeridir: gecikme, iki kulağın sesi, mono ya da stereo.
- **Bağlantı kopunca durmaz.** İşitme cihazı koparsa kulaklık gecikmesiz çalmaya devam eder, cihaz dönünce yeniden eşitlenir.
- **Kendisi az gecikme ekler.** Güvenlik tamponu bilgisayarına göre 6 ile 20 ms arasında kalır, ses kesilirse kendiliğinden büyür.
- **Web videolarını da eşitleyebilir.** İsteğe bağlı [tarayıcı eklentisi](extensions/lip-sync/README.md) görüntüyü sese uyacak kadar bekletir. Deneysel.
- **Klasik Bluetooth ile LE Audio'yu ayırt eder.** İkisinin gecikmesi ayrı tutulur. LE Audio gerçek bir cihazla henüz denenmedi.
- **Her şeyi yerine koyar.** Açıkken Windows'un ses çıkışını değiştirir, kapatınca eskisini geri verir.

## Gerekenler

- Windows 11 ve [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) (Windows 11'de genellikle hazır gelir)
- Kablolu bir kulaklık ve Bluetooth işitme cihazı ya da kulaklık
- Kullanmadığın bir ses çıkışı, örneğin `Realtek Digital Output`

macOS için derleniyor ama gerçek bir Mac'te henüz kullanılmadı.

## Başlarken

Zip dosyasını [Releases](https://github.com/kaanvega/duoear/releases/latest) sayfasından indir, kendi klasörüne çıkar ve `duoear.exe` dosyasını çalıştır. Program henüz imzalı değil, bu yüzden Windows ilk açılışta uyarabilir. İstersen [kendin de derleyebilirsin](docs/details.md#building).

1. İki cihazı da bağla, DuoEar'ı başlat. İlk açılışta her kulağında ne olduğunu sorar: cihazı kafanın o yanına sürükle ya da yanındaki **L** veya **R** düğmesine bas.
2. Tık tuşuna bas. Her kulakta saniyede bir tık duyarsın.
3. Tek tık duyana kadar kadranı çevir. Denediğimiz işitme cihazında klasik Bluetooth için değer 160 ile 215 ms arasında çıktı.
4. Yanlışlıkla değişmesin diye kilit tuşuna bas.

Bundan sonra DuoEar tepside durur. Windows ile başlatma gibi ayarlar güç anahtarının yanındaki dişlide. Profil değiştirmek ya da çıkmak için tepsi simgesine sağ tıkla.

### Kısayollar

Pencere kapalıyken de çalışır. `Ctrl+Alt+Shift` basılıyken:

| Tuş | İşlev |
|---|---|
| `Sağ` / `Sol` | Gecikme ±5 ms |
| `Yukarı` / `Aşağı` | Gecikme ±1 ms |
| `T` | Test tıkı |
| `D` | DuoEar'ı aç ya da kapat |

## Bilmen gerekenler

- Videolarda ses, Bluetooth bağlantın kadar geç gelir. DuoEar iki kulağını eşitler ama Bluetooth'u hızlandıramaz, dudaklar biraz kayabilir. Tarayıcıda bunu [video eklentisi](extensions/lip-sync/README.md) telafi edebilir.
- Ses kesilirse ayarlardan **Düşük gecikmeli ses akışı**'nı kapat.
- Bir program işitme cihazının mikrofonunu açarsa klasik Bluetooth telefon kalitesine düşer. Başka bir mikrofon seç.
- DuoEar tıbbi bir cihaz değildir ve işitme cihazının ayarlarını değiştirmez.

## Durum

Erken aşamada, şimdilik bir kişi kullanıyor. Hataları [Issues](https://github.com/kaanvega/duoear/issues) bölümüne yazabilirsin. `duoear-cli --list` çıktısını da ekle.

## Lisans

[MIT](LICENSE)

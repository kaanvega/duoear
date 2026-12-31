<p align="center">
  <img src="docs/tr/hero.png" alt="DuoEar: tek ses, iki kulak, aynı anda. Uygulama penceresinde gecikme 180 ms, sol kulakta işitme cihazı, sağ kulakta kablolu kulaklık görünüyor">
</p>

# DuoEar

**Bilgisayarını iki kulağınla duy: birinde kablolu kulaklık, öbüründe Bluetooth işitme cihazı, ikisi aynı anda.** Windows 11 için ücretsiz ve açık kaynak bir tepsi uygulaması.

<p align="center">
  <a href="https://github.com/kaanvega/duoear/releases/latest"><b>⬇ Windows 11 için indir</b></a>
  &nbsp;·&nbsp; <a href="#başlarken">Başlarken</a>
  &nbsp;·&nbsp; <a href="#sorular">Sorular</a>
  &nbsp;·&nbsp; <a href="docs/details.md">Teknik ayrıntılar (İngilizce)</a>
  &nbsp;·&nbsp; <a href="README.md">English</a>
</p>

<p align="center">
  <a href="https://github.com/kaanvega/duoear/releases/latest"><img src="https://img.shields.io/github/v/release/kaanvega/duoear?label=s%C3%BCr%C3%BCm&color=2d8cff" alt="Son sürüm"></a>
  <a href="https://github.com/kaanvega/duoear/actions/workflows/ci.yml"><img src="https://github.com/kaanvega/duoear/actions/workflows/ci.yml/badge.svg" alt="CI"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/lisans-MIT-3bd16f" alt="MIT lisansı"></a>
</p>

Bir kulağında işitme cihazı varsa ve öbürüyle iyi duyuyorsan Windows seni seçim yapmaya zorlar: ses ya cihaza gider ya kulaklığa. İkisine birden çaldığında da Bluetooth geç kalır ve her şeyi iki kez duyarsın.

<p align="center">
  <img src="docs/tr/sync.png" alt="DuoEar yokken işitme cihazı kulaklıktan 180 ms sonra çalıyor. DuoEar ile kulaklık 180 ms bekletiliyor ve ikisi birlikte çalıyor">
</p>

DuoEar ikisine birden çalar, kablolu tarafı da Bluetooth yetişene kadar bekletir.

## İki tık tek tık olana kadar kadranı çevir

<p align="center">
  <img src="docs/tr/main.gif" width="420" alt="DuoEar çalışırken: kadran 0'dan 180 ms'ye dönüyor, kilit tuşu bir ışık turuyla kapanıyor, kanal tuşu stereoya geçiyor ve sol kulağın sesi açılıyor">
</p>

Araştıracak sayı, yapacak ölçüm yok. İki kulağında da test tıkı çalar, tek tık duyana kadar kadranı çevirir ve kilitlersin.

## Cihazı kulağına sürükle

<p align="center">
  <img src="docs/tr/setup.gif" width="420" alt="Kurulum: işitme cihazı çizili kafanın sol kulağına, EarPods sağ kulağına sürükleniyor, kafa her kulağa dönüyor ve Kaydet yanıyor">
</p>

DuoEar ilk açılışta her kulağında ne olduğunu sorar. Profiller cihazları, gecikmeleri ve ses düzeyleriyle birlikte hatırlar.

## Olan biteni haber verir

<p align="center">
  <img src="docs/tr/card.gif" width="360" alt="Tepsinin üstünde küçük bir kart: sol kulak kopuyor, yeniden bağlanıyor, kart hâlâ tek tık mı diye soruyor ve gecikme kartın üstünde 200 ms yapılıyor">
</p>

DuoEar sistem tepsisinde yaşar. Pencere kapalıyken bir şey değişirse küçük bir kart çıkıp haber verir ve kendiliğinden gider. Simge sesle birlikte oynar, kopan işitme cihazını sarı halkayla gösterir.

## Neler yapar

- **Bütün ayarlar bir bakışta görünür.** Her tuşun çevresindeki ışık onun değeridir: gecikme, iki kulağın sesi, mono ya da stereo.
- **Bağlantı kopunca durmaz.** İşitme cihazı koparsa kulaklık gecikmesiz çalmaya devam eder, cihaz dönünce yeniden eşitlenir ve tepsideki kartta gecikmeyi yoklayabilirsin.
- **Kendisi az gecikme ekler.** Güvenlik tamponu bilgisayarına göre 6 ile 20 ms arasında kalır, ses kesilirse kendiliğinden büyür.
- **Web videolarını da eşitleyebilir.** İsteğe bağlı [tarayıcı eklentisi](extensions/lip-sync/README.md) görüntüyü sese uyacak kadar bekletir. Deneysel.
- **Klasik Bluetooth ile LE Audio'yu ayırt eder.** İkisinin gecikmesi ayrı tutulur. LE Audio gerçek bir cihazla henüz denenmedi.
- **Her şeyi yerine koyar.** Açıkken Windows'un ses çıkışını değiştirir, kapatınca eskisini geri verir.

## Gerekenler

- Windows 11 ve [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) (Windows 11'de genellikle hazır gelir)
- Kablolu bir kulaklık ve Bluetooth işitme cihazı ya da kulaklık
- Kullanmadığın bir ses çıkışı, örneğin optik çıkış ya da sanal kablo. DuoEar kendisi seçer, bulamazsa sorar

macOS için derleniyor ama gerçek bir Mac'te henüz kullanılmadı.

## Başlarken

Zip dosyasını [Releases](https://github.com/kaanvega/duoear/releases/latest) sayfasından indir, kendi klasörüne çıkar ve `duoear.exe` dosyasını çalıştır. Program henüz imzalı değil, bu yüzden Windows ilk açılışta uyarabilir. İstersen [kendin de derleyebilirsin](docs/details.md#building).

1. İki cihazı da bağla, DuoEar'ı başlat. İlk açılışta her kulağında ne olduğunu sorar: cihazı kafanın o yanına sürükle ya da yanındaki **L** veya **R** düğmesine bas.
2. Tık tuşuna bas. Her kulakta saniyede bir tık duyarsın.
3. Tek tık duyana kadar kadranı çevir. Denediğimiz işitme cihazında klasik Bluetooth için değer 160 ile 215 ms arasında çıktı.
4. Yanlışlıkla değişmesin diye kilit tuşuna bas.

**Kurulum, Windows'un sesi hangi çıkışa vereceğini mi soruyor?** DuoEar kendiliğinden alabileceği sessiz bir çıkış bulamadı. Dinlemediğin birini seç, örneğin hoparlörü olmayan bir monitör. Sonra değiştirmek istersen dişlide, **Gelişmiş** altındaki **Ses kaynağı**'nda.

Bundan sonra DuoEar tepside durur. Windows ile başlatma gibi ayarlar güç anahtarının yanındaki dişlide. Profil değiştirmek ya da çıkmak için tepsi simgesine sağ tıkla.

### Kısayollar

Pencere kapalıyken de çalışır. `Ctrl+Alt+Shift` basılıyken:

| Tuş | İşlev |
|---|---|
| `Sağ` / `Sol` | Gecikme ±5 ms |
| `Yukarı` / `Aşağı` | Gecikme ±1 ms |
| `T` | Test tıkı |
| `D` | DuoEar'ı aç ya da kapat |

## Sorular

**Windows 11 bunu kendisi yapamıyor mu?** Windows'un paylaşılan ses özelliği iki LE Audio cihazına ses gönderir. Kablolu kulaklıkla Bluetooth cihazını birlikte kullanmayı kapsamaz.

**Benim işitme cihazımla çalışır mı?** Windows cihazı ses çıkışı olarak gösteriyorsa çalışması gerekir. DuoEar şimdiye kadar klasik Bluetooth üzerinden tek bir işitme cihazıyla ayarlandı, bu yüzden [seninkinde nasıl olduğunu yaz](https://github.com/kaanvega/duoear/issues).

**Normal Bluetooth kulaklıkla olur mu?** DuoEar bütün Bluetooth çıkışlarına aynı davranır; işitme cihazının yerini bir Bluetooth kulaklık alabilir.

**Bir yere veri gönderiyor mu?** Hayır. Ses bilgisayarında işlenir; hesap ve telemetri yok.

## Bilmen gerekenler

- Videolarda ses, Bluetooth bağlantın kadar geç gelir. DuoEar iki kulağını eşitler ama Bluetooth'u hızlandıramaz, dudaklar biraz kayabilir. Tarayıcıda bunu [video eklentisi](extensions/lip-sync/README.md) telafi edebilir.
- Ses kesilirse ayarlardan **Düşük gecikmeli ses akışı**'nı kapat.
- Bir program işitme cihazının mikrofonunu açarsa klasik Bluetooth telefon kalitesine düşer. Başka bir mikrofon seç.
- DuoEar tıbbi bir cihaz değildir ve işitme cihazının ayarlarını değiştirmez.

## Bir sonraki kişiye ulaşsın

DuoEar daha yeni ve onu deneyen her kulakla iyileşiyor.

- **Denedin mi?** Cihazını ve işe yarayan gecikmeyi [Issues](https://github.com/kaanvega/duoear/issues) bölümüne yaz. Hata bildiriyorsan ayarların sonundaki **Sorun bildir**'e bas ve kopyaladığını yapıştır.
- **Beğendin mi?** Yıldız vermen başkalarının onu bulmasını kolaylaştırır.
- **İki kulağı farklı duyan birini tanıyor musun?** Ona bu sayfayı gönder.

## Lisans

[MIT](LICENSE)

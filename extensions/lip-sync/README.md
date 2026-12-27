# DuoEar Lip-Sync

A browser extension for Chrome, Edge and Brave. It holds web video back by the delay DuoEar reports, so lips and speech line up. Experimental: tested in Edge with a test video, not yet on the big video sites.

[Türkçe](#türkçe)

## Install

1. In DuoEar, open the settings (the gear) and turn on **Video lip-sync bridge**.
2. Open `chrome://extensions`, or `edge://extensions` in Edge, and turn on **Developer mode**.
3. Choose **Load unpacked** and pick this `lip-sync` folder. Keep the folder where it is; the browser reads it from there.
4. Play a video. The number on the extension's icon is the delay in milliseconds.

## Good to know

- When DuoEar is off or one ear is missing, the video is not delayed.
- **Fine trim** makes up for a slow or fast screen. **Manual delay** works without DuoEar.
- Protected video, such as Netflix, cannot be delayed. The extension leaves it alone.
- It needs access to every page because a video can be on any page. It talks only to DuoEar on this PC (`127.0.0.1:41920`) and sends nothing anywhere else.

## Türkçe

Chrome, Edge ve Brave için tarayıcı eklentisi. Web videosunu DuoEar'ın bildirdiği gecikme kadar bekletir, dudaklarla ses eşleşir. Deneysel: Edge'de bir deneme videosuyla sınandı, büyük video sitelerinde henüz denenmedi.

1. DuoEar'da ayarları (dişli) aç ve **Video dudak senkronu köprüsü**'nü aç.
2. `chrome://extensions` (Edge'de `edge://extensions`) adresinde **Geliştirici modu**'nu aç.
3. **Paketlenmemiş öğe yükle** de ve bu `lip-sync` klasörünü seç. Klasörü yerinden oynatma, tarayıcı onu oradan okur.
4. Bir video oynat. Simgedeki sayı milisaniye olarak gecikmedir.

DuoEar kapalıyken ya da bir kulak bağlı değilken video geciktirilmez. Netflix gibi korumalı videolar geciktirilemez. Eklenti yalnız bu bilgisayardaki DuoEar ile konuşur, başka yere bir şey göndermez.

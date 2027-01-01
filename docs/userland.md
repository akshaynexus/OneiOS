# iOS userland

Userland includes guest apps, startup services, preferences and helper binaries.
Check the session type before changing any files. For a device that already boots,
start with [installed component updates](../CLAUDE.md#existing-phone-installations).

## Choose the right layer

- **App or Home Screen problem**. Check the [installed app and guest UI](guest-apps.md)
  and [startup evidence](guest-startup.md) before changing the image.
- **Image build**. The [image builder](image-format.md) runs the guest hook. Inspect policy
  with `oneios-tool image tweaks daemons`. Keep image generation separate from phone staging.
- **Native service problem**. Check the [native supervisor](native-supervision.md) and
  [hardware bridge](hardware.md). A dated hosted XNU result does not establish native support.

## Find a reference

| Topic | What it covers |
| --- | --- |
| [Guest apps and Home Screen](guest-apps.md) | Installation, wallpaper behavior and recording. |
| [Guest layout and daemon policy](guest-layout.md) | Image hook, paths, root tweaks and daemon selection. |
| [App Store and FairPlay records](guest-store.md) | Service integration history and test scope. |
| [Guest platform differences](guest-platform.md) | Device identity, iPadOS differences, Wi-Fi import and VPN consent. |
| [Guest startup and helpers](guest-startup.md) | Boot contract, helper processes, early boot tests and performance records. |
| [Guest service records](guest-services.md) | Service policy, historical service checks and extensions. |
| [Native guest behavior and recovery](guest-recovery.md) | Icons, clock, camera, location and migration behavior. |

## Section links

Use these links to open individual topics in the full reference.

- <a id="1-how-to-run-it"></a>[1. How to run it](guest-layout.md#1-how-to-run-it)
- <a id="2-layouts"></a>[2. Layouts](guest-layout.md#2-layouts)
- <a id="3-the-tweaks"></a>[3. The tweaks](guest-layout.md#3-the-tweaks)
- <a id="ambient-clock-recovery"></a>[Ambient clock recovery](guest-recovery.md#ambient-clock-recovery)
- <a id="apple-music-subscription-lookup-on-the-s24-ultra"></a>[Apple Music subscription lookup on the S24 Ultra](guest-services.md#apple-music-subscription-lookup-on-the-s24-ultra)
- <a id="chrono-startup-on-v54"></a>[Chrono startup on V54](guest-services.md#chrono-startup-on-v54)
- <a id="home-on-native-ios"></a>[Home on native iOS](guest-apps.md#home-on-native-ios)
- <a id="import-a-saved-wi-fi-network"></a>[Import a saved Wi-Fi network](guest-platform.md#import-a-saved-wi-fi-network)
- <a id="install-user-apps"></a>[Install user apps](guest-apps.md#install-user-apps)
- <a id="native-app-store-and-music-service-audit"></a>[Native App Store and Music service audit](guest-services.md#native-app-store-and-music-service-audit)
- <a id="native-cellular-call-services"></a>[Native cellular call services](guest-recovery.md#native-cellular-call-services)
- <a id="native-gps-daemon-selection"></a>[Native GPS daemon selection](guest-recovery.md#native-gps-daemon-selection)
- <a id="native-iphone-storefront-jobs"></a>[Native iPhone storefront jobs](guest-services.md#native-iphone-storefront-jobs)
- <a id="native-passbook-widget-services"></a>[Native Passbook widget services](guest-services.md#native-passbook-widget-services)
- <a id="native-sensor-still-processing"></a>[Native sensor still processing](guest-recovery.md#native-sensor-still-processing)
- <a id="persistent-icon-recovery"></a>[Persistent icon recovery](guest-recovery.md#persistent-icon-recovery)
- <a id="screen-recording"></a>[Screen recording](guest-apps.md#screen-recording)
- <a id="split-status-bar"></a>[Split status bar](guest-platform.md#split-status-bar)
- <a id="v54-rear-camera-on-boot-48"></a>[V54 rear camera on Boot 48](guest-recovery.md#v54-rear-camera-on-boot-48)
- <a id="vpn-consent-on-the-software-guest"></a>[VPN consent on the software guest](guest-platform.md#vpn-consent-on-the-software-guest)

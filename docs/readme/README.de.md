[English](README.en.md) · [Русский](README.ru.md) · [Українська](README.uk.md) · **Deutsch**

# Julfys-iOS

**iOS 27** auf dem **Samsung Galaxy S23** (Snapdragon 8 Gen 2 / `SM8550`) ausführen, ohne etwas zu flashen. Das iOS-Image liegt in einem normalen Ordner auf dem Handy, und der Linux-Kernel von Android läuft darunter weiter.

![Device](https://img.shields.io/badge/Device-Galaxy%20S23%20%7C%20SM8550-555555?style=flat-square)
![iOS](https://img.shields.io/badge/iOS-27-007AFF?style=flat-square&logo=apple&logoColor=white)
![Status](https://img.shields.io/badge/Status-experimental-orange?style=flat-square)
![License](https://img.shields.io/badge/License-MIT-blue?style=flat-square)

> **Status: experimentell.** iOS startet auf dem S23 mit GPU-Beschleunigung, Touch, Tasten, Audio und Vibration. Die Grafik ruckelt noch stark, WLAN hat Fehler.
> Jedes Galaxy S23 funktioniert, sofern Root-Zugriff vorhanden ist (siehe [Voraussetzungen](#voraussetzungen)).

[So funktioniert es](#so-funktioniert-es) · [Status](#status) · [Voraussetzungen](#voraussetzungen) · [Installation](#installation) · [Aus dem Quellcode bauen](#aus-dem-quellcode-bauen) · [Zurück zu One UI](#zurück-zu-one-ui) · [Bekannte Probleme](#bekannte-probleme) · [Repository-Struktur](#repository-struktur) · [Danksagung](#danksagung) · [Lizenz](#lizenz)

---

## So funktioniert es

Das iOS-Userland braucht Apples XNU-Kernel. Deshalb startet Julfys-iOS ein aus dem Quellcode gebautes XNU als normalen Userspace-Prozess auf dem Linux-Kernel von One UI. Android wird nie ersetzt.

- **Es wird nichts geflasht.** Das iOS-Image liegt in einem eigenen Verzeichnis. Kernel und Partitionen von One UI bleiben unberührt.
- **Hardware wird durchgereicht, nicht von Grund auf emuliert.** Die Runtime stellt eine `virtio-mmio`-Maschine bereit, die auf dem Host aufsetzt: GPU (Adreno 740 über Vulkan), Display, Touch, Audio, WLAN, Bluetooth und Vibration.
- **Sicherer Ausstieg.** Halte **Lauter + Leiser** gedrückt, um zu One UI zurückzukehren. Die Runtime belegt die Seitentasten nie exklusiv und schreibt nie nach `/sys/power`.

Julfys-iOS basiert auf [OneiOS](https://github.com/akshaynexus/OneiOS) und wurde auf das S23 angepasst.

---

## Status

| Bereich | Zustand | Hinweise |
|---|---|---|
| Boot | ✅ | iOS startet auf der Hardware |
| GPU (Metal → Vulkan auf Adreno 740) | 🟡 | Funktioniert, aber mit starkem Ruckeln |
| Touch und Hardware-Tasten | ✅ | |
| Audioausgabe | ✅ | |
| Vibration | ✅ | |
| WLAN | 🟡 | Funktioniert, mit Fehlern |
| Zurück zu One UI | ✅ | Per Tastenkombination oder vom PC/Laptop über ADB |
| Display / Bildwiederholrate | ❓ | |
| Bluetooth | ❓ | |
| Kamera, Mobilfunk, Sensoren | Nicht begonnen | |

Legende: ✅ funktioniert · 🟡 teilweise · ❌ defekt · ❓ ungetestet

**Nicht geplant:** Face ID, Apple Wallet / Apple Pay, native Anrufe und SMS.

---

## Voraussetzungen

| | |
|---|---|
| **Handy** | Jedes Galaxy S23 |
| **Root-Zugriff** | Eines von beidem reicht: Root (KernelSU / Magisk), ein Root-Exploit oder ein geflashtes Gerät |
| **Freier Speicher** | <!-- UPDATE: z. B. 20 GB --> |
| **Host-PC (optional)** | Linux x86_64 oder macOS, zum Bauen und für die Rückkehr zu One UI über ADB |

---

## Installation

1. Lade das neueste Paket von [Releases](https://github.com/julfy-0/Julfys-iOS/releases/latest) herunter.
2. Installiere die Begleit-App oder kopiere das Runtime-Paket auf das Handy. <!-- UPDATE: genaue Schritte für dein Release-Format -->
3. Lass das Tool beim ersten Start die benötigten Apple-IPSW-Teile **direkt vom Apple-CDN** laden.
4. Starte iOS über die App oder eine Root-Shell. <!-- UPDATE: genauer Befehl -->

**In diesem Repository und in den Releases werden keine Apple-Binärdateien verteilt.**

---

## Aus dem Quellcode bauen

```sh
git clone --recursive --branch s23-perf-on-main https://github.com/julfy-0/Julfys-iOS
cd Julfys-iOS

# UPDATE: durch deinen echten Build-Einstiegspunkt ersetzen
./build.sh all
```

Benötigt werden Rust (mit dem Target `aarch64-linux-android`), das Android NDK und ein Linux- oder macOS-Host. Details stehen in [`docs/building.md`](docs/building.md). <!-- UPDATE: Link anlegen oder entfernen -->

---

## Zurück zu One UI

Es gibt zwei Wege zurück:

- **Am Handy:** **Lauter + Leiser** gedrückt halten.
- **Vom PC/Laptop:** per ADB verbinden und die Runtime in einer Root-Shell beenden. <!-- UPDATE: genauer Befehl -->

In beiden Fällen bleiben deine One-UI-Installation und deine Daten unverändert.

---

## Bekannte Probleme

| Bereich | Zustand |
|---|---|
| **GPU-Leistung** | Die Beschleunigung funktioniert, aber die Bildausgabe ist unregelmäßig und die Oberfläche ruckelt stark |
| **WLAN** | Verbindet sich und funktioniert, aber mit Fehlern |
| Kamera | Nicht implementiert |
| Mobilfunk / SMS / Anrufe | Nicht geplant |
| Sensoren | Nicht implementiert |
| Temperatur unter Last | Ungetestet |

---

## Repository-Struktur

| Pfad | Inhalt |
|---|---|
| `runtime/` | Userspace-XNU-Host und Hardware-Brücken |
| `kernel/` | XNU-Patchserie und S23-Geräteprofil |
| `drivers/` | iOS-seitige Treiber für die Host-Brücken |
| `userland/` | iOS-Userland-Tweaks und Grafik-Plug-ins |
| `tools/` | Build- und Geräte-Hilfswerkzeuge |
| `profiles/` | S23-Hostprofil und festgelegte IPSW-Manifeste |
| `docs/` | Architektur, Build und Hardware-Notizen |

<!-- UPDATE: Tabelle an den echten Dateibaum anpassen -->

---

## Mitwirken

- **Keine Apple-Dateien in Git oder Releases.** IPSWs, Kernelcaches, Kexts und erzeugte Images bleiben in Ordnern, die in `.gitignore` stehen.
- **Dokumentation gehört zum Code.** Aktualisiere das passende Dokument im selben Commit.
- Fehlerberichte sollten Gerätemodell, iOS-Build und das Runtime-Log enthalten.

---

## Danksagung

Julfys-iOS baut auf der Arbeit dieser Projekte auf:

| Projekt | Beitrag |
|---|---|
| [OneiOS](https://github.com/akshaynexus/OneiOS) | Hosted-XNU-Runtime, Kernel-Patchserie und Werkzeuge, auf denen dieser Port basiert |
| [OneOS](https://github.com/fahadalijaved/OneOS) und [OneLineage](https://github.com/WeWaffles/OneLineage) | Modell für das Hot-Switching von Containern |
| [UniXNU](https://github.com/UniXNU/UniXNU) und [Droid-VM](https://github.com/Droid-VM) | XNU auf Nicht-Apple-ARM64, `drm2kgsl`, virtio-Gasttreiber |
| [metal2vulkan](https://github.com/steelbrain/metal2vulkan) und [Mesa / Turnip](https://gitlab.freedesktop.org/mesa/mesa) | Metal-zu-Vulkan-Runtime und Adreno-Vulkan-Treiber |
| [Darling](https://github.com/darlinghq/darling) | Inspiration für Mach und XNU unter Linux |

---

## Lizenz

Der eigene Code von Julfys-iOS steht unter der **MIT-Lizenz** ([LICENSE](LICENSE)). Drittanbieter- und Upstream-Komponenten, darunter XNU-Patches unter APSL-2.0, behalten ihre ursprünglichen Lizenzen.

*Julfys-iOS ist ein unabhängiges Open-Source-Projekt und steht in keiner Verbindung zu Apple Inc. oder Samsung Electronics.*

<div align="center">

<!-- Animated Cyber-Cyan Wave Header -->
<img width="100%" src="https://capsule-render.vercel.app/api?type=waving&color=0:060B12,50:0A2E44,100:00D7CD&height=210&section=header&text=ARES%20IDE&fontSize=72&fontColor=E6FBFF&fontAlignY=38&animation=twinkling&desc=Native%20Rust%20Embedded%20Hardware%20Suite&descAlignY=62&descSize=18" alt="ARES IDE Header" />

<!-- Animated Typing Tagline -->
<a href="https://github.com/">
  <img src="https://readme-typing-svg.demolab.com?font=JetBrains+Mono&weight=600&size=20&duration=2600&pause=900&color=00E5FF&center=true&vCenter=true&width=720&lines=Lightweight+Native+Embedded+IDE+Built+in+Rust+%2B+egui;Arduino+%E2%80%A2+ESP-IDF+%E2%80%A2+STM32+Unified+Workspace;Interactive+3D+Pinouts+%26+Live+Code-Synced+LED+Simulation;Real-Time+Oscilloscope+%2B+On-Demand+arduino-cli+Libraries" alt="Typing SVG" />
</a>

<br/>

<!-- Tech & Status Badges -->
![Rust](https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=00E5FF)
![egui](https://img.shields.io/badge/egui%20%2F%20eframe-0D1B2A?style=for-the-badge&logo=rust&logoColor=38BDF8)
![Arduino](https://img.shields.io/badge/Arduino_CLI-00979D?style=for-the-badge&logo=arduino&logoColor=white)
![ESP32](https://img.shields.io/badge/ESP--IDF-E7352C?style=for-the-badge&logo=espressif&logoColor=white)
![STM32](https://img.shields.io/badge/STM32_Cube-03234B?style=for-the-badge&logo=stmicroelectronics&logoColor=3B82F6)
![Linux](https://img.shields.io/badge/Linux_Native-111827?style=for-the-badge&logo=linux&logoColor=22C55E)

</div>

---

## ⚡ What is ARES IDE?

**ARES IDE** is a fast, lightweight, hardware-accelerated embedded development environment written in **Rust (`eframe`/`egui`)**. Instead of shipping heavy Electron runtimes or bundling gigabytes of unused SDKs, ARES IDE delivers a sleek glassmorphic UI with real-time 3D hardware interaction while downloading toolchains and libraries **strictly on demand**.

<div align="center">
  <img src="assets/login_bg.png" alt="ARES IDE PCB Backdrop" width="85%" style="border-radius: 12px;" />
</div>

---

## 🛰️ Supported Hardware Platforms

<div align="center">

| <img src="assets/arduino_3d.png" width="140" /> | <img src="assets/esp32_3d.png" width="140" /> | <img src="assets/stm32_3d.png" width="140" /> |
| :---: | :---: | :---: |
| **ARDUINO WORKSPACE** | **ESP-IDF STUDIO** | **STM32 CUBE WORKSPACE** |
| Verify & Upload via `arduino-cli` | ESP32, ESP32-S3, C3, C6 | ST-LINK (SWD/JTAG), UART & DFU |
| Uno, Nano, Mega, R4 WiFi, Mark 4 | Interactive `sdkconfig` | Hex & ASCII Memory Viewer |
| On-Demand Library Manager | Build, Flash & Telemetry | Flash, Erase & Sector Verification |

</div>

---

## ✨ Key Features

- **Glassmorphic 60 FPS Native UI** — GPU-rendered dark-tech interface with animated PCB trace pulses and zero Electron overhead.
- **Interactive 3D Hardware Pinout** — Color-coded angled callout badges (`3.3V`, `5V`, `GND`, `D13`, `TX/RX`, `SWD`) with hover specs directly over 3D isometric board renders.
- **Code-Synced Live LED Simulation** — Parses `delay()`, `pdMS_TO_TICKS()`, and `HAL_Delay()` directly from your active code tab and blinks the onboard LED in real time.
- **Split-Screen Oscilloscope & Serial Terminal** — Real-time waveform plotter paired side-by-side with live build & serial logs.
- **Zero-Bloat On-Demand Library Manager** — Searches the live official Arduino registry and installs libraries via background `arduino-cli` threads without inflating the IDE binary.

---

## 🏗️ Architecture

```mermaid
flowchart LR
    UI["ARES IDE Frontend<br/>(Rust + egui / eframe)"]
    PIN["3D Pinout & LED Sim<br/>(src/pinout.rs)"]
    SCOPE["Live Oscilloscope<br/>(src/scope.rs)"]
    CLI["arduino-cli Backend<br/>(Background Threads)"]
    MCU["Connected Hardware<br/>(Arduino / ESP32 / STM32)"]

    UI --> PIN
    UI --> SCOPE
    UI <--> CLI
    CLI <--> MCU
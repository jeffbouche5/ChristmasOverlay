# 🎄 ChristmasOverlay

**ChristmasOverlay** is a lightweight desktop overlay for Windows written in **Rust**, using **GPU DirectComposition** rendering to add festive Christmas decorations directly onto your screen and active application windows. *(Note: The in-app system tray menu is currently in French).*

---

## ✨ Features

* **Dynamic Window Garlands:** Animated fairy lights and snow accumulation that dynamically track and frame your active windows (or your focused window only).
* **6 Lighting Modes (*Mode des lumières*):**
  * **Christmas Magic (*Féerie de Noël*):** Automatic cycling through patterns.
  * **Warm Sparks (*Étincelles chaudes*):** Gentle, cozy twinkling.
  * **Light Wave (*Vague lumineuse*):** Smooth flowing color waves.
  * **Alternating Blink (*Clignotement alterné*):** Classic rhythmic flashing.
  * **Chasing Lights (*Chenillard*):** Running marquee light effect.
  * **Soft Glow (*Lueur douce*):** Static ambient lighting.
* **Spawnable Animated Entities (*Faire apparaître une entité*):** Trigger random or specific characters to appear on your screen:
  * Santa Claus (*Père Noël*)
  * Rudolph the Reindeer (*Renne*)
  * Christmas Elf (*Lutin de Noël*)
  * Yeti (*Yéti*)
  * Smurf (*Schtroumpf*)
  * Jack Skellington (*This is Halloween*)
  * Nami (*One Piece*)
* **Snow & Festive Atmosphere:** Falling golden-dust snowflakes, snow caps on window borders, mini Christmas trees, baubles, and interactive snow-clearing controls (including a snowplow trigger).
* **System Tray Controls:** Easily toggle individual effects, switch between all windows or active-window mode, and pause the overlay anytime.

---

## 🚀 Download & Run

1. Go to the [**Releases**](../../releases) section on the right.
2. Download `ChristmasOverlay.exe` from the latest release.
3. Double-click to launch — a small Christmas tree icon will appear in your Windows system tray (bottom-right taskbar) to customize your settings.

---

## 🛠️ Build from Source

If you want to compile the project yourself (Windows only, requires [Rust](https://www.rust-lang.org/)):

* **Option 1 (Easiest):** Double-click `build.bat` at the root of the repository.
* **Option 2 (Terminal):** Run the following command:
  ```bash
  cargo build --release

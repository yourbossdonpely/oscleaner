# dev.to launch post — copy/paste ready
# Editor fields (fill these in the dev.to editor, NOT in the body):
#   Title: OS Cleaner by Don PELY — the system cleaner that never scares you into deleting
#   Tags (max 4): opensource, rust, showdev, productivity
#   Cover: https://raw.githubusercontent.com/yourbossdonpely/oscleaner/main/docs/screenshots/v0.13-polish-care.png
# --- body starts below this line ---

![OS Cleaner icon](https://raw.githubusercontent.com/yourbossdonpely/oscleaner/main/brand/os-cleaner-icon-512.png)

Every cleanup app I tried had the same energy: big red warnings, scary numbers, and a "FIX EVERYTHING NOW" button that never quite says what it is about to destroy. So I built the opposite.

**[OS Cleaner](https://github.com/yourbossdonpely/oscleaner)** is a free, MIT-licensed system cleaner and disk analyzer for **Windows, macOS, and Linux**. It answers one question — *"what is eating my disk?"* — and removes only what is genuinely waste, with evidence, your approval, and a way back.

![Smart Care screen](https://raw.githubusercontent.com/yourbossdonpely/oscleaner/main/docs/screenshots/v0.13-polish-care.png)

## The safety model is the whole point

- **Preview → approve → recoverable action.** Deletions go to the trash first, or behind a backup with one-click restore.
- **Never silent, never permanent.** No background deleting, no scare tactics.
- **Guards at execution time.** Driver removal refuses anything your hardware uses; container removal refuses images a container needs; privacy clearing refuses running browsers.

## What it does (v0.13, 19 modules)

- **Disk Insight** — hardlink-aware scanner, sortable table, treemap, largest + oldest files
- **My Clutter** — BLAKE3 duplicate finder and similar-image groups (perceptual hash)
- **App Updater** — winget on Windows, Homebrew on macOS, approve-first per app
- **Performance** — startup manager with backup-first disable, DNS flush
- **Deep modules** — stale drivers, AppX, component store, installer orphans, leftovers, containers, downloads, cloud folders, browser privacy, mail attachments

![Mail attachments screen](https://raw.githubusercontent.com/yourbossdonpely/oscleaner/main/docs/screenshots/v0.13-polish-mail.png)

## Under the hood

Tauri 2 + React + Rust. Every release is gated on 45 Rust unit tests, a real typechecked build, and scripted end-to-end runs that drive the actual app UI — including live removal roundtrips verified on disk. CI ships 7 installers per release: Windows setup + MSI, universal macOS DMG (Intel + Apple Silicon), Linux AppImage/DEB/RPM.

## Get it

- ⬇️ **[Download the latest release](https://github.com/yourbossdonpely/oscleaner/releases)** (free, unsigned builds for now — certs are the one thing on the shopping list)
- ⭐ **[Star the repo](https://github.com/yourbossdonpely/oscleaner)** — it genuinely helps an indie project get found
- 🐛 Issues and ideas welcome — the roadmap is public in the README

Next up: beta dogfooding, signed builds, and the app stores. If you've ever lost a file to a cleaner that "knew best," this one is for you.

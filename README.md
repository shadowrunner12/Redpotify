<div align="center">

<img src="static/logo.svg" width="96" alt="Redpotify logo" />

# Redpotify | ردپاتیفای

**پخش‌کنندهٔ موسیقی دسکتاپ، سبک و سریع، با ظاهر اسپاتیفای**

ساخته‌شده با Rust • Tauri v2 • Svelte 5 — مناسب ویندوز ۱۱ و لپ‌تاپ‌های قدیمی

[![Tauri](https://img.shields.io/badge/Tauri-v2-FFC131?logo=tauri&logoColor=white)](#)
[![Rust](https://img.shields.io/badge/Rust-2021-E50914?logo=rust&logoColor=white)](#)
[![Svelte](https://img.shields.io/badge/Svelte-5-FF3E00?logo=svelte&logoColor=white)](#)
[![Platform](https://img.shields.io/badge/Windows-11-0078D4?logo=windows11&logoColor=white)](#)
[![Release](https://img.shields.io/github/v/release/shadowrunner12/Redpotify?color=E50914)](https://github.com/shadowrunner12/Redpotify/releases)

🇮🇷 فارسی &nbsp;|&nbsp; [🇬🇧 English](README.en.md)

</div>

---

## 📸 تصاویر برنامه

<div align="center">
<img src="docs/screenshots/home.jpg" width="95%" alt="صفحه اصلی" />
<br/><br/>
<img src="docs/screenshots/lyrics.jpg" width="47%" alt="متن آهنگ و اکولایزر" />
<img src="docs/screenshots/settings.jpg" width="47%" alt="تنظیمات و پروکسی" />

<sub>صفحه اصلی • متن همگام و اکولایزر • تنظیمات و مدیریت پروکسی</sub>
</div>

> تصاویر بالا نمونهٔ طراحی (Mockup) هستند و ممکن است با ظاهر دقیق نسخهٔ فعلی کمی تفاوت داشته باشند.

<div dir="rtl">

## ✨ ویژگی‌ها

| | |
|---|---|
| 🎨 **رابط قرمز، مشکی و سفید** | الهام‌گرفته از اسپاتیفای، با **حالت Low-Spec** برای لپ‌تاپ‌های قدیمی و مصرف رم کم |
| 🔄 **همگام‌سازی حساب رایگان Spotify** | ورود از طریق WebView داخلی یا کوکی `sp_dc` با TOTP (RFC 6238) و پیکربندی قابل به‌روزرسانی Pathfinder GraphQL؛ فید خانه، پلی‌لیست‌ها، آهنگ‌های لایک‌شده، جستجوی زنده و همگام‌سازی واقعی لایک/آنلایک |
| 🔊 **موتور صوتی بومی Rust** | پخش با `rodio` و `symphonia`، اکولایزر ۳ باندی زنده، جلو/عقب، صف پخش، شافل Fisher-Yates و حالت‌های تکرار |
| 🎯 **منابع صوتی ماژولار** | تطبیق هوشمند آهنگ از طریق Piped / `yt-dlp` و امکان انتخاب دستی منبع با یک کلیک، ذخیره‌شده دائمی در SQLite |
| 🎤 **متن همگام آهنگ** | متن زمان‌دار و ساده از LRCLIB، کلیک برای پرش به خط مورد نظر و کش محلی SQLite |
| ⬇️ **دانلود آفلاین** | دانلود در پوشهٔ Music و پخش مستقیم از دیسک بدون اینترنت یا پروکسی |
| 🌐 **مدیریت پروکسی** | پروکسی سیستم، دستی HTTP/HTTPS/SOCKS5، پروکسی تفکیکی (اسپاتیفای در برابر صدا) و تست زندهٔ اتصال |
| 🪟 **یکپارچگی با ویندوز ۱۱** | System Tray و پخش پس‌زمینه، کلیدهای مدیا (SMTC)، منوی راست‌کلیک، محدودیت کش LRU و میان‌برها: `Space`، `Alt+←/→`، `L`، `Q`، `/` |

## 🛠️ فناوری‌ها

**Backend:** Rust • Tauri v2 • Tokio • Reqwest (rustls, SOCKS) • Rusqlite • Rodio / Symphonia
**Frontend:** Svelte 5 • TypeScript • Vite • Tailwind CSS • Lucide

## 🚀 ساخت و اجرا

**پیش‌نیاز:** Node.js، Rust (stable) و [پیش‌نیازهای Tauri v2](https://v2.tauri.app/start/prerequisites/)

```bash
npm install
npm run tauri dev      # اجرای توسعه
npm run tauri build    # ساخت نصب‌کننده
```

### 📦 ساخت نصب‌کنندهٔ ویندوز ۱۱ با GitHub Actions

1. وارد تب **Actions** در گیت‌هاب شوید.
2. ورک‌فلوی **Release Windows 11 Installer** را انتخاب و روی **Run workflow** بزنید.
3. پس از اتمام، فایل `.exe` یا `.msi` را از بخش **Releases** دانلود کنید.

## ⚖️ نکتهٔ حقوقی

این پروژه مستقل است و هیچ وابستگی یا تأییدیه‌ای از Spotify ندارد. مسئولیت رعایت قوانین و شرایط استفادهٔ سرویس‌ها بر عهدهٔ کاربر است.

</div>

<div align="center">

⭐ اگر پروژه برایتان مفید بود، ستاره بدهید!

</div>

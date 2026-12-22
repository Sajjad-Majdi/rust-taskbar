//! Every Windows settings page for search (Sajjad 2026-11-29: «personalize می‌نوشتم ... نمی‌اومد»), found by its
//! English and Persian names and the words people use for it, plus a few classic tools (Device Manager...) and
//! simple on/off settings that are changed right in the result (registry, `Mode::DryRun` in tests).
//!
//! Quick Settings things (Wi-Fi, Bluetooth, volume, dark mode...) are not offered as switches in search (Sajjad:
//! «چیزهایی که توی تنظیمات سریع هست نیاز نیست تو سرچ بیاد»): their deeper pages are here instead. Background,
//! lock screen and theme pages do show.
use crate::settings::{Kind, Mode, Setting};
use crate::util::*;
use serde_json::{Value, json};

macro_rules! p {
    ($uri:expr, $en:expr, $fa:expr, [$($w:expr),*]) => {
        Setting { id: $uri, en: $en, fa: $fa, words: &[$($w),*], uri: $uri, kind: Kind::Link, admin: false }
    };
}

macro_rules! t {
    ($id:expr, $en:expr, $fa:expr, [$($w:expr),*], $uri:expr) => {
        Setting { id: $id, en: $en, fa: $fa, words: &[$($w),*], uri: $uri, kind: Kind::Toggle, admin: false }
    };
}

/// Settings pages (ms-settings:) and classic tools (run:...). The id is the address.
pub const PAGES: &[Setting] = &[
    // System
    p!("ms-settings:display", "Display", "نمایشگر", ["screen", "monitor", "display settings", "resolution", "scale", "brightness", "صفحه نمایش", "مانیتور", "رزولوشن", "وضوح", "روشنایی", "تنظیمات نمایشگر"]),
    p!("ms-settings:display-advanced", "Advanced display", "نمایشگر پیشرفته", ["refresh rate", "hz", "hertz", "نرخ تازه‌سازی", "هرتز"]),
    p!("ms-settings:display-advancedgraphics", "Graphics", "گرافیک", ["gpu", "graphics card", "hdr", "کارت گرافیک", "جی پی یو"]),
    p!("ms-settings:nightlight", "Night light", "نور شب", ["blue light", "warm", "night", "شب", "نور آبی"]),
    p!("ms-settings:sound", "Sound", "صدا", ["audio", "speaker", "speakers", "headphones", "volume", "output", "input", "صوت", "بلندگو", "هدفون", "میزان صدا", "خروجی صدا", "ورودی صدا"]),
    p!("ms-settings:sound-devices", "Sound devices", "دستگاه‌های صوتی", ["audio devices", "microphone", "دستگاه صوتی"]),
    p!("ms-settings:apps-volume", "Volume mixer", "میکسر صدا", ["mixer", "app volume", "صدای برنامه‌ها"]),
    p!("ms-settings:notifications", "Notifications", "اعلان‌ها", ["notification", "alerts", "toast", "اعلان", "نوتیفیکیشن"]),
    p!("ms-settings:quiethours", "Do not disturb", "مزاحم نشوید", ["dnd", "focus assist", "silence notifications", "قطع اعلان"]),
    p!("ms-settings:focus", "Focus", "تمرکز", ["focus session", "pomodoro", "جلسه تمرکز"]),
    p!("ms-settings:powersleep", "Power and battery", "نیرو و باتری", ["power", "sleep", "screen off", "battery", "power mode", "lid", "انرژی", "باتری", "خواب", "خاموشی صفحه", "حالت انرژی"]),
    p!("ms-settings:batterysaver", "Energy saver", "صرفه‌جویی انرژی", ["battery saver", "saver", "صرفه جویی باتری", "ذخیره باتری"]),
    p!("ms-settings:storagesense", "Storage", "فضای ذخیره‌سازی", ["disk", "disk space", "free space", "storage sense", "cleanup", "temp files", "دیسک", "فضا", "حافظه", "پاکسازی", "فایل‌های موقت"]),
    p!("ms-settings:disksandvolumes", "Disks and volumes", "دیسک‌ها و درایوها", ["drive", "partition", "volume", "درایو", "پارتیشن"]),
    p!("ms-settings:savelocations", "Where new content is saved", "محل ذخیره محتوای جدید", ["save location", "default drive", "محل ذخیره"]),
    p!("ms-settings:crossdevice", "Nearby sharing", "اشتراک‌گذاری نزدیک", ["share", "nearby", "اشتراک"]),
    p!("ms-settings:multitasking", "Multitasking", "چندوظیفگی", ["snap", "snap windows", "alt tab", "virtual desktops", "چند وظیفه", "چسباندن پنجره", "دسکتاپ مجازی"]),
    p!("ms-settings:activation", "Activation", "فعال‌سازی", ["activate", "product key", "license", "فعالسازی", "لایسنس", "کلید محصول"]),
    p!("ms-settings:troubleshoot", "Troubleshoot", "عیب‌یابی", ["fix", "problem", "repair", "troubleshooter", "رفع مشکل", "عیب یابی"]),
    p!("ms-settings:recovery", "Recovery", "بازیابی", ["reset", "reset this pc", "advanced startup", "go back", "ریست", "بازنشانی", "راه‌اندازی پیشرفته"]),
    p!("ms-settings:project", "Projecting to this PC", "نمایش روی این رایانه", ["miracast", "wireless display", "نمایش بی‌سیم"]),
    p!("ms-settings:remotedesktop", "Remote Desktop", "دسک‌تاپ از راه دور", ["rdp", "remote", "ریموت", "از راه دور"]),
    p!("ms-settings:clipboard", "Clipboard", "کلیپ‌بورد", ["copy paste", "clipboard history", "کپی", "کلیپبورد"]),
    p!("ms-settings:about", "About", "درباره این رایانه", ["about this pc", "pc name", "rename pc", "specs", "system info", "computer name", "ram", "مشخصات", "نام رایانه", "اطلاعات سیستم", "سیستم"]),
    // Bluetooth and devices
    p!("ms-settings:bluetooth", "Bluetooth and devices", "بلوتوث و دستگاه‌ها", ["bluetooth", "pair", "devices", "add device", "بلوتوث", "دستگاه", "جفت کردن"]),
    p!("ms-settings:connecteddevices", "Devices", "دستگاه‌ها", ["device", "connected devices", "دستگاه‌های متصل"]),
    p!("ms-settings:printers", "Printers and scanners", "چاپگرها و اسکنرها", ["printer", "scanner", "print", "پرینتر", "اسکنر", "چاپ", "چاپگر"]),
    p!("ms-settings:mobile-devices", "Mobile devices", "دستگاه‌های همراه", ["phone", "phone link", "android", "گوشی", "موبایل"]),
    p!("ms-settings:camera", "Cameras", "دوربین‌ها", ["webcam", "camera", "وبکم", "دوربین"]),
    p!("ms-settings:mousetouchpad", "Mouse", "ماوس", ["mouse", "pointer speed", "scroll", "cursor speed", "left handed", "موس", "سرعت نشانگر", "اسکرول"]),
    p!("ms-settings:devices-touchpad", "Touchpad", "تاچ‌پد", ["trackpad", "gestures", "three finger", "تاچپد", "حرکات لمسی"]),
    p!("ms-settings:pen", "Pen and Windows Ink", "قلم", ["stylus", "ink", "قلم نوری"]),
    p!("ms-settings:autoplay", "AutoPlay", "پخش خودکار", ["autorun", "usb drive", "اجرای خودکار"]),
    p!("ms-settings:usb", "USB", "یو‌اس‌بی", ["usb", "یو اس بی", "فلش"]),
    // Network and internet
    p!("ms-settings:network-status", "Network and internet", "شبکه و اینترنت", ["network", "internet", "connection", "network status", "شبکه", "اینترنت", "اتصال"]),
    p!("ms-settings:network-wifi", "Wi-Fi", "وای‌فای", ["wifi", "wireless", "wlan", "وایفای", "بی‌سیم"]),
    p!("ms-settings:network-wifisettings", "Known networks", "شبکه‌های شناخته‌شده", ["saved networks", "forget network", "manage known networks", "شبکه‌های ذخیره‌شده", "فراموش کردن شبکه"]),
    p!("ms-settings:network-ethernet", "Ethernet", "اترنت", ["lan", "cable", "wired", "کابل شبکه", "شبکه سیمی"]),
    p!("ms-settings:network-vpn", "VPN", "وی‌پی‌ان", ["vpn", "فیلترشکن", "وی پی ان"]),
    p!("ms-settings:network-mobilehotspot", "Mobile hotspot", "نقطه اتصال تلفن همراه", ["hotspot", "tethering", "share internet", "هات اسپات", "اشتراک اینترنت"]),
    p!("ms-settings:network-airplanemode", "Airplane mode", "حالت هواپیما", ["flight mode", "airplane", "حالت پرواز", "پرواز"]),
    p!("ms-settings:network-proxy", "Proxy", "پروکسی", ["proxy server", "پراکسی"]),
    p!("ms-settings:network-dialup", "Dial-up", "شماره‌گیری", ["dial up", "modem", "مودم"]),
    p!("ms-settings:network-advancedsettings", "Advanced network settings", "تنظیمات پیشرفته شبکه", ["adapter", "network adapter", "dns", "ip address", "network reset", "آداپتور", "دی ان اس", "آی پی", "بازنشانی شبکه"]),
    p!("ms-settings:datausage", "Data usage", "مصرف داده", ["data limit", "metered", "traffic", "حجم مصرفی", "مصرف اینترنت"]),
    // Personalization (the desktop's right-click "Personalize")
    p!("ms-settings:personalization", "Personalization", "شخصی‌سازی", ["personalize", "personalise", "customize", "customise", "look", "appearance", "شخصی سازی", "ظاهر"]),
    p!("ms-settings:personalization-background", "Background", "پس‌زمینه", ["wallpaper", "desktop background", "slideshow", "picture", "desktop picture", "والپیپر", "تصویر زمینه", "پس زمینه", "پس‌زمینه دسکتاپ", "اسلایدشو", "عکس پس زمینه"]),
    p!("ms-settings:colors", "Colors", "رنگ‌ها", ["color", "colour", "colours", "accent color", "dark mode", "light mode", "transparency", "رنگ", "رنگ تاکیدی", "حالت تاریک", "حالت روشن", "شفافیت"]),
    p!("ms-settings:themes", "Themes", "تم‌ها", ["theme", "desktop icons", "تم", "پوسته", "آیکون‌های دسکتاپ"]),
    p!("ms-settings:lockscreen", "Lock screen", "صفحه قفل", ["lock screen picture", "screen saver", "screensaver", "قفل صفحه", "محافظ صفحه"]),
    p!("ms-settings:personalization-textinput", "Text input", "ورودی متن", ["touch keyboard", "emoji panel", "صفحه‌کلید لمسی"]),
    p!("ms-settings:personalization-start", "Start", "شروع", ["start menu", "منوی شروع", "استارت"]),
    p!("ms-settings:personalization-start-places", "Folders on Start", "پوشه‌های کنار دکمه روشن‌خاموش", ["start folders", "پوشه‌های استارت"]),
    p!("ms-settings:taskbar", "Taskbar", "نوار وظیفه", ["taskbar settings", "tray", "system tray", "notification area", "تسکبار", "نوار وظیفه", "سینی سیستم"]),
    p!("ms-settings:fonts", "Fonts", "فونت‌ها", ["font", "typeface", "قلم", "فونت"]),
    p!("ms-settings:deviceusage", "Device usage", "نحوه استفاده از دستگاه", ["usage", "استفاده"]),
    // Apps
    p!("ms-settings:appsfeatures", "Installed apps", "برنامه‌های نصب‌شده", ["uninstall", "remove app", "apps and features", "programs", "حذف برنامه", "برنامه‌ها", "نرم افزارها", "حذف نرم افزار"]),
    p!("ms-settings:advanced-apps", "Advanced app settings", "تنظیمات پیشرفته برنامه‌ها", ["app install source", "archive apps", "منبع نصب برنامه"]),
    p!("ms-settings:defaultapps", "Default apps", "برنامه‌های پیش‌فرض", ["default browser", "open with", "file association", "default", "مرورگر پیش فرض", "باز کردن با", "پیش فرض"]),
    p!("ms-settings:optionalfeatures", "Optional features", "ویژگی‌های اختیاری", ["features", "add feature", "ویژگی‌ها"]),
    p!("ms-settings:appsforwebsites", "Apps for websites", "برنامه‌ها برای وب‌سایت‌ها", ["websites", "وب‌سایت"]),
    p!("ms-settings:videoplayback", "Video playback", "پخش ویدیو", ["video", "hdr video", "ویدئو", "ویدیو"]),
    p!("ms-settings:startupapps", "Startup apps", "برنامه‌های راه‌اندازی", ["startup", "start at sign in", "autostart", "run at startup", "استارتاپ", "اجرای خودکار", "برنامه‌های شروع"]),
    p!("ms-settings:maps", "Offline maps", "نقشه‌های آفلاین", ["maps", "نقشه"]),
    // Accounts
    p!("ms-settings:accounts", "Accounts", "حساب‌ها", ["account", "user", "حساب", "کاربر", "اکانت"]),
    p!("ms-settings:yourinfo", "Your info", "اطلاعات شما", ["profile picture", "account picture", "عکس حساب"]),
    p!("ms-settings:emailandaccounts", "Email and accounts", "ایمیل و حساب‌ها", ["email", "mail", "ایمیل"]),
    p!("ms-settings:signinoptions", "Sign-in options", "گزینه‌های ورود", ["password", "pin", "windows hello", "fingerprint", "face", "رمز", "پسورد", "رمز عبور", "اثر انگشت", "پین"]),
    p!("ms-settings:family-group", "Family", "خانواده", ["family", "parental", "کنترل والدین"]),
    p!("ms-settings:otherusers", "Other users", "کاربران دیگر", ["add user", "new user", "guest", "افزودن کاربر", "کاربر جدید"]),
    p!("ms-settings:backup", "Windows backup", "پشتیبان‌گیری ویندوز", ["backup", "onedrive", "بکاپ", "پشتیبان"]),
    p!("ms-settings:workplace", "Access work or school", "دسترسی به کار یا مدرسه", ["work", "school", "domain", "دامنه"]),
    // Time and language
    p!("ms-settings:dateandtime", "Date and time", "تاریخ و ساعت", ["date", "time", "clock", "time zone", "timezone", "sync time", "تاریخ", "ساعت", "منطقه زمانی", "زمان"]),
    p!("ms-settings:regionlanguage", "Language and region", "زبان و منطقه", ["language", "region", "display language", "keyboard layout", "add keyboard", "persian", "farsi", "زبان", "منطقه", "کیبورد", "صفحه کلید", "فارسی", "زبان کیبورد"]),
    p!("ms-settings:typing", "Typing", "تایپ", ["autocorrect", "spelling", "text suggestions", "تصحیح خودکار", "املا"]),
    p!("ms-settings:speech", "Speech", "گفتار", ["voice", "voice typing", "تایپ صوتی", "صدا به متن"]),
    // Gaming
    p!("ms-settings:gaming-gamebar", "Game Bar", "نوار بازی", ["xbox game bar", "game bar", "گیم بار"]),
    p!("ms-settings:gaming-gamedvr", "Captures", "ضبط‌ها", ["record", "screen record", "capture", "ضبط صفحه", "فیلمبرداری از صفحه"]),
    p!("ms-settings:gaming-gamemode", "Game Mode", "حالت بازی", ["gaming", "game", "games", "بازی", "گیم"]),
    // Accessibility
    p!("ms-settings:easeofaccess-display", "Text size", "اندازه متن", ["font size", "bigger text", "larger text", "اندازه فونت", "بزرگ کردن متن"]),
    p!("ms-settings:easeofaccess-visualeffects", "Visual effects", "جلوه‌های بصری", ["animation effects", "animations", "scrollbars", "انیمیشن", "جلوه‌ها"]),
    p!("ms-settings:easeofaccess-mousepointer", "Mouse pointer and touch", "نشانگر ماوس و لمس", ["pointer size", "cursor size", "pointer color", "اندازه نشانگر", "رنگ نشانگر"]),
    p!("ms-settings:easeofaccess-cursor", "Text cursor", "مکان‌نمای متن", ["caret", "cursor thickness", "مکان نما"]),
    p!("ms-settings:easeofaccess-magnifier", "Magnifier", "ذره‌بین", ["zoom", "magnify", "ذره بین", "بزرگنمایی"]),
    p!("ms-settings:easeofaccess-colorfilter", "Color filters", "فیلترهای رنگ", ["color blind", "grayscale", "invert colors", "کوررنگی", "سیاه و سفید"]),
    p!("ms-settings:easeofaccess-highcontrast", "Contrast themes", "تم‌های کنتراست", ["high contrast", "contrast", "کنتراست بالا"]),
    p!("ms-settings:easeofaccess-narrator", "Narrator", "راوی", ["screen reader", "صفحه خوان"]),
    p!("ms-settings:easeofaccess-audio", "Audio accessibility", "صدا در دسترسی‌پذیری", ["mono audio", "صدای مونو"]),
    p!("ms-settings:easeofaccess-closedcaptioning", "Captions", "زیرنویس", ["subtitles", "live captions", "زیرنویس زنده"]),
    p!("ms-settings:easeofaccess-keyboard", "Accessibility keyboard", "صفحه‌کلید در دسترسی‌پذیری", ["sticky keys", "filter keys", "on-screen keyboard", "کلیدهای چسبنده", "صفحه کلید روی صفحه"]),
    p!("ms-settings:easeofaccess-mouse", "Mouse keys", "کلیدهای ماوس", ["mouse keys", "numpad mouse"]),
    p!("ms-settings:easeofaccess-speechrecognition", "Voice access", "دسترسی صوتی", ["voice control", "speech recognition", "تشخیص گفتار"]),
    // Privacy and security
    p!("ms-settings:privacy", "Privacy and security", "حریم خصوصی و امنیت", ["privacy", "permissions", "حریم خصوصی", "امنیت", "مجوزها"]),
    p!("ms-settings:windowsdefender", "Windows Security", "امنیت ویندوز", ["defender", "antivirus", "virus", "firewall", "ویروس", "آنتی ویروس", "دیفندر", "فایروال"]),
    p!("ms-settings:findmydevice", "Find my device", "یافتن دستگاه من", ["lost", "track", "پیدا کردن دستگاه"]),
    p!("ms-settings:deviceencryption", "Device encryption", "رمزگذاری دستگاه", ["bitlocker", "encrypt", "رمزنگاری", "بیت لاکر"]),
    p!("ms-settings:developers", "For developers", "برای توسعه‌دهندگان", ["developer mode", "dev mode", "sudo", "حالت توسعه‌دهنده", "برنامه نویس"]),
    p!("ms-settings:privacy-location", "Location", "مکان", ["gps", "location services", "موقعیت مکانی", "لوکیشن"]),
    p!("ms-settings:privacy-webcam", "Camera permissions", "دسترسی دوربین", ["camera access", "webcam access", "اجازه دوربین"]),
    p!("ms-settings:privacy-microphone", "Microphone permissions", "دسترسی میکروفون", ["microphone", "mic", "میکروفون", "میک"]),
    p!("ms-settings:privacy-general", "General privacy", "حریم خصوصی عمومی", ["advertising id", "tracking", "شناسه تبلیغات"]),
    p!("ms-settings:privacy-feedback", "Diagnostics and feedback", "عیب‌یابی و بازخورد", ["telemetry", "diagnostic data", "feedback", "بازخورد", "داده‌های عیب‌یابی"]),
    p!("ms-settings:privacy-activityhistory", "Activity history", "تاریخچه فعالیت", ["history", "timeline", "تاریخچه"]),
    p!("ms-settings:search-permissions", "Search permissions", "مجوزهای جستجو", ["safe search", "search history", "جستجوی امن"]),
    p!("ms-settings:cortana-windowssearch", "Searching Windows", "جستجو در ویندوز", ["indexing", "index", "search index", "ایندکس", "فهرست‌بندی"]),
    // Windows Update
    p!("ms-settings:windowsupdate", "Windows Update", "به‌روزرسانی ویندوز", ["update", "updates", "check for updates", "آپدیت", "بروزرسانی", "به روز رسانی", "آپدیت ویندوز"]),
    p!("ms-settings:windowsupdate-history", "Update history", "تاریخچه به‌روزرسانی", ["installed updates", "uninstall update", "تاریخچه آپدیت"]),
    p!("ms-settings:windowsupdate-options", "Advanced update options", "گزینه‌های پیشرفته به‌روزرسانی", ["delivery optimization", "active hours", "pause updates", "توقف آپدیت", "ساعات فعال"]),
    p!("ms-settings:windowsupdate-optionalupdates", "Optional updates", "به‌روزرسانی‌های اختیاری", ["driver updates", "drivers", "آپدیت درایور", "درایور"]),
    p!("ms-settings:windowsinsider", "Windows Insider Program", "برنامه Windows Insider", ["insider", "preview builds", "اینسایدر"]),
    // classic tools (not settings pages, but what people look for in the same breath)
    p!("run:control.exe", "Control Panel", "کنترل پنل", ["control panel", "classic settings", "کنترل‌پنل"]),
    p!("run:devmgmt.msc", "Device Manager", "مدیریت دستگاه", ["drivers", "hardware", "device manager", "درایورها", "سخت افزار", "دیوایس منیجر"]),
    p!("run:diskmgmt.msc", "Disk Management", "مدیریت دیسک", ["partition", "format drive", "پارتیشن بندی", "فرمت"]),
    p!("run:services.msc", "Services", "سرویس‌ها", ["service", "windows services", "سرویس"]),
    p!("run:taskschd.msc", "Task Scheduler", "زمان‌بندی وظایف", ["scheduled tasks", "cron", "زمانبندی"]),
    p!("run:eventvwr.msc", "Event Viewer", "نمایشگر رویداد", ["logs", "event log", "لاگ", "رویدادها"]),
    p!("run:regedit.exe", "Registry Editor", "ویرایشگر رجیستری", ["registry", "regedit", "رجیستری"]),
    p!("run:sysdm.cpl", "System properties", "ویژگی‌های سیستم", ["computer name", "performance options", "virtual memory", "page file", "system protection", "restore point", "حافظه مجازی", "نقطه بازیابی"]),
    p!("run:envvars", "Environment variables", "متغیرهای محیطی", ["path", "environment", "env", "path variable", "متغیر محیطی", "پث"]),
    p!("run:ncpa.cpl", "Network connections", "اتصالات شبکه", ["adapters", "network adapters", "ncpa", "کارت شبکه"]),
    p!("run:mmsys.cpl", "Sound control panel", "تنظیمات کلاسیک صدا", ["playback devices", "recording devices", "mmsys", "دستگاه‌های پخش"]),
    p!("run:appwiz.cpl", "Programs and Features", "برنامه‌ها و ویژگی‌ها", ["add remove programs", "uninstall a program", "windows features", "افزودن یا حذف برنامه"]),
    p!("run:powercfg.cpl", "Power options", "گزینه‌های انرژی", ["power plan", "power scheme", "طرح انرژی", "پاور پلن"]),
    p!("run:main.cpl", "Mouse properties", "ویژگی‌های ماوس", ["double click speed", "pointers", "سرعت دابل کلیک"]),
    p!("run:folders", "File Explorer options", "گزینه‌های فایل اکسپلورر", ["folder options", "hidden files", "file extensions", "گزینه‌های پوشه"]),
    p!("run:credentials", "Credential Manager", "مدیریت اعتبارنامه‌ها", ["saved passwords", "credentials", "رمزهای ذخیره‌شده"]),
    p!("run:compmgmt.msc", "Computer Management", "مدیریت رایانه", ["management", "users and groups", "مدیریت کامپیوتر"]),
];

/// On/off settings changed right in the result (none of them is in Quick Settings).
pub const TOGGLES: &[Setting] = &[
    t!("transparency", "Transparency effects", "جلوه‌های شفافیت", ["transparency", "transparent", "blur", "acrylic", "شفافیت", "شفاف"], "ms-settings:colors"),
    t!("titleaccent", "Accent colour on title bars", "رنگ تاکیدی روی نوار عنوان", ["title bar color", "title bars", "window borders", "accent", "نوار عنوان", "رنگ پنجره"], "ms-settings:colors"),
    t!("fileext", "Show file extensions", "نمایش پسوند فایل‌ها", ["extensions", "file extension", "hide extensions", "پسوند", "پسوند فایل"], "run:folders"),
    t!("hiddenfiles", "Show hidden files", "نمایش فایل‌های مخفی", ["hidden", "hidden files", "hidden folders", "مخفی", "فایل مخفی", "پوشه مخفی"], "run:folders"),
    t!("cliphistory", "Clipboard history", "تاریخچه کلیپ‌بورد", ["clipboard history", "win v", "تاریخچه کپی"], "ms-settings:clipboard"),
];

pub fn find(id: &str) -> Option<&'static Setting> {
    PAGES.iter().chain(TOGGLES).find(|s| s.id == id)
}

// ---------------------------------------------------------------------------------------------------------------
// search

/// Words that only say "settings" ("تنظیمات صفحه قفل" = "lock screen").
const FILLER: &[&str] = &["settings", "setting", "تنظیمات", "تنظیم", "page", "options", "تنظیمات‌", "change", "open"];

fn words(s: &str) -> Vec<String> {
    crate::search::fold(s).split(|c: char| c.is_whitespace() || c == '-' || c == '/' || c == '(' || c == ')').filter(|w| !w.is_empty()).map(String::from).collect()
}

/// One typed word against one word of a name: a start ("pers" -> personalization), the same stem ("personalize" ->
/// personalization, "notify" -> notifications), or the same word.
fn word_hit(q: &str, w: &str) -> bool {
    if w.starts_with(q) {
        return true;
    }
    let (qc, wc): (Vec<char>, Vec<char>) = (q.chars().collect(), w.chars().collect());
    if qc.len() < 5 {
        return false;
    }
    let common = qc.iter().zip(&wc).take_while(|(a, b)| a == b).count();
    common >= 5 && common + 2 >= qc.len().min(wc.len())
}

/// How well `q` finds setting `s`: the best of its names, then every typed word in some word of its names.
/// None for weak matches (letters in order), which bring noise with hundreds of pages.
pub fn score(q: &str, s: &Setting) -> Option<(i32, Vec<usize>, usize)> {
    let qw: Vec<String> = words(q).into_iter().filter(|w| !FILLER.contains(&w.as_str())).collect();
    if qw.is_empty() {
        return None;
    }
    let qn = qw.join(" ");
    let mut names: Vec<&str> = vec![s.en, s.fa];
    names.extend_from_slice(s.words);
    // a hit in the page's own name beats the same hit in one of its other words ("display": Advanced display above
    // Language and region's "display language")
    let best = names
        .iter()
        .enumerate()
        .filter_map(|(i, n)| crate::search::score(&qn, n).map(|(sc, m)| (sc, m, i)))
        .filter(|x| x.0 >= 400)
        .map(|(sc, m, i)| (if i > 1 { sc - 150 } else { sc }, m, i))
        .max_by_key(|x| x.0);
    if best.is_some() {
        return best;
    }
    // every typed word in some word of any of its names ("change wallpaper", "personalize")
    let bag: Vec<String> = names.iter().flat_map(|n| words(n)).collect();
    let all = qw.iter().all(|q| bag.iter().any(|w| word_hit(q, w)));
    if all {
        // found in the page's own title (not only in its other words): a little higher ("notify" -> Notifications,
        // not Taskbar's "notification area")
        let title: Vec<String> = words(s.en).into_iter().chain(words(s.fa)).collect();
        let in_title = qw.iter().all(|q| title.iter().any(|w| word_hit(q, w)));
        let i = if crate::layout::is_persian(q) { 1 } else { 0 };
        return Some((600 - (qw.len() as i32 - 1) * 10 + if in_title { 20 } else { 0 }, vec![], i));
    }
    None
}

/// The settings pages, classic tools and in-place switches for `q`.
pub fn search(q: &str, max: usize) -> Vec<crate::search::Hit> {
    let persian = crate::layout::is_persian(q);
    let mut v: Vec<crate::search::Hit> = PAGES
        .iter()
        .chain(TOGGLES)
        .filter_map(|s| {
            let (sc, m, i) = score(q, s)?;
            let (title, matched) = if i == 1 || (persian && i > 1) { (s.fa.to_string(), if i == 1 { m } else { vec![] }) } else { (s.en.to_string(), if i == 0 { m } else { vec![] }) };
            // a switch a little above the page it lives on
            let bonus = if s.kind == Kind::Toggle { 5 } else { 0 };
            Some(crate::search::Hit { kind: "setting", title, detail: section(s.id).to_string(), target: s.id.to_string(), score: sc - 10 + bonus, matched })
        })
        .collect();
    v.sort_by(|a, b| b.score.cmp(&a.score).then(a.title.len().cmp(&b.title.len())));
    v.truncate(max);
    v
}

/// The part of Settings a page is in (the row's second line).
pub fn section(id: &str) -> &'static str {
    let p = id.trim_start_matches("ms-settings:");
    if id.starts_with("run:") {
        return "Windows tool";
    }
    if TOGGLES.iter().any(|t| t.id == id) {
        return "Switch";
    }
    match p {
        _ if p.starts_with("display") || p.starts_with("sound") || ["nightlight", "notifications", "quiethours", "focus", "powersleep", "batterysaver", "storagesense", "disksandvolumes", "savelocations", "crossdevice", "multitasking", "activation", "troubleshoot", "recovery", "project", "remotedesktop", "clipboard", "about", "apps-volume"].contains(&p) => "System",
        _ if p.starts_with("network") || p == "datausage" => "Network and internet",
        _ if p.starts_with("personalization") || ["colors", "themes", "lockscreen", "taskbar", "fonts", "deviceusage"].contains(&p) => "Personalization",
        _ if ["bluetooth", "connecteddevices", "printers", "mobile-devices", "camera", "mousetouchpad", "devices-touchpad", "pen", "autoplay", "usb"].contains(&p) => "Bluetooth and devices",
        _ if ["appsfeatures", "advanced-apps", "defaultapps", "optionalfeatures", "appsforwebsites", "videoplayback", "startupapps", "maps"].contains(&p) => "Apps",
        _ if ["accounts", "yourinfo", "emailandaccounts", "signinoptions", "family-group", "otherusers", "backup", "workplace"].contains(&p) => "Accounts",
        _ if ["dateandtime", "regionlanguage", "typing", "speech"].contains(&p) => "Time and language",
        _ if p.starts_with("gaming") => "Gaming",
        _ if p.starts_with("easeofaccess") => "Accessibility",
        _ if p.starts_with("privacy") || ["windowsdefender", "findmydevice", "deviceencryption", "developers", "search-permissions", "cortana-windowssearch"].contains(&p) => "Privacy and security",
        _ if p.starts_with("windowsupdate") || p == "windowsinsider" => "Windows Update",
        _ => "Settings",
    }
}

/// A Segoe Fluent Icons glyph for a page or switch.
pub fn glyph(id: &str) -> Option<u32> {
    let p = id.trim_start_matches("ms-settings:");
    let g = match p {
        "display" | "display-advanced" | "project" => 0xE7F4,
        "display-advancedgraphics" => 0xF211,
        "nightlight" => 0xE708,
        _ if p.starts_with("sound") || p == "apps-volume" || p == "easeofaccess-audio" => 0xE767,
        "notifications" | "quiethours" | "focus" => 0xE7E7,
        "powersleep" | "batterysaver" | "run:powercfg.cpl" => 0xE83F,
        "storagesense" | "disksandvolumes" | "savelocations" | "run:diskmgmt.msc" => 0xEDA2,
        "multitasking" => 0xE7C4,
        "activation" => 0xE8D7,
        "troubleshoot" => 0xE90F,
        "recovery" => 0xE777,
        "remotedesktop" => 0xE8AF,
        "clipboard" | "cliphistory" => 0xE77F,
        "about" | "run:sysdm.cpl" => 0xE946,
        "bluetooth" => 0xE702,
        "printers" => 0xE749,
        "mousetouchpad" | "devices-touchpad" | "easeofaccess-mouse" | "easeofaccess-mousepointer" | "run:main.cpl" => 0xE962,
        "camera" | "privacy-webcam" => 0xE722,
        _ if p.starts_with("network") || p == "datausage" || p == "run:ncpa.cpl" => 0xE968,
        "personalization" | "themes" | "lockscreen" => 0xE771,
        "personalization-background" => 0xEB9F,
        "colors" | "transparency" | "titleaccent" | "easeofaccess-colorfilter" | "easeofaccess-highcontrast" => 0xE790,
        "taskbar" | "personalization-start" | "personalization-start-places" => 0xE8A9,
        "fonts" | "easeofaccess-display" => 0xE8D2,
        "appsfeatures" | "advanced-apps" | "optionalfeatures" | "startupapps" | "run:appwiz.cpl" => 0xE71D,
        "defaultapps" | "appsforwebsites" => 0xE7AC,
        _ if p.starts_with("gaming") => 0xE7FC,
        "accounts" | "yourinfo" | "emailandaccounts" | "family-group" | "otherusers" | "workplace" => 0xE77B,
        "signinoptions" | "run:credentials" => 0xE8D7,
        "backup" => 0xE753,
        "dateandtime" => 0xE787,
        "regionlanguage" | "typing" | "personalization-textinput" => 0xE765,
        _ if p.starts_with("easeofaccess") => 0xE776,
        _ if p.starts_with("privacy") || ["windowsdefender", "findmydevice", "deviceencryption", "search-permissions"].contains(&p) => 0xEA18,
        "developers" | "run:regedit.exe" | "run:envvars" => 0xE943,
        _ if p.starts_with("windowsupdate") || p == "windowsinsider" => 0xE895,
        "fileext" | "hiddenfiles" | "run:folders" => 0xE8B7,
        "cortana-windowssearch" => 0xE721,
        _ => return None,
    };
    Some(g)
}

// ---------------------------------------------------------------------------------------------------------------
// the switches (HKCU registry; read when drawn, changed only in Mode::Apply)

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const DWM: &str = r"Software\Microsoft\Windows\DWM";
const ADVANCED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const CLIPBOARD: &str = r"Software\Microsoft\Clipboard";

/// (key, value name, value when on, value when off, default when missing)
fn toggle_reg(id: &str) -> Option<(&'static str, &'static str, u32, u32, u32)> {
    Some(match id {
        "transparency" => (PERSONALIZE, "EnableTransparency", 1, 0, 1),
        "titleaccent" => (DWM, "ColorPrevalence", 1, 0, 0),
        "fileext" => (ADVANCED, "HideFileExt", 0, 1, 1),
        "hiddenfiles" => (ADVANCED, "Hidden", 1, 2, 2),
        "cliphistory" => (CLIPBOARD, "EnableClipboardHistory", 1, 0, 0),
        _ => return None,
    })
}

pub fn is_toggle(id: &str) -> bool {
    toggle_reg(id).is_some()
}

/// The switch's state now (None: not a switch).
pub fn toggle_state(id: &str) -> Option<bool> {
    let (key, name, on, _, def) = toggle_reg(id)?;
    let v = crate::settings::reg_dword(windows::Win32::System::Registry::HKEY_CURRENT_USER, key, name).unwrap_or(def);
    Some(v == on)
}

pub fn set_toggle(id: &str, want: bool, mode: Mode) -> Res<Value> {
    let (key, name, on, off, _) = toggle_reg(id).ok_or_else(|| format!("{id} is not a switch"))?;
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("set HKCU\\{key}\\{name} = {} ({id} {})", if want { on } else { off }, if want { "on" } else { "off" })}));
    }
    crate::settings::reg_set_dword(key, name, if want { on } else { off })?;
    match id {
        "fileext" | "hiddenfiles" => unsafe {
            // open Explorer windows draw the change at once
            use windows::Win32::UI::Shell::*;
            SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
            crate::settings::broadcast_setting("ShellState");
        },
        _ => crate::settings::broadcast_setting("ImmersiveColorSet"),
    }
    Ok(json!({id: want}))
}

/// The second line of a setting's row: its section, and a switch's state.
pub fn detail(id: &str) -> Option<String> {
    let s = find(id)?;
    Some(match toggle_state(id) {
        Some(on) => format!("Setting · {}", if on { "On" } else { "Off" }),
        None if s.id.starts_with("run:") => "Windows tool".to_string(),
        None => format!("Settings · {}", section(id)),
    })
}

/// Open a page or a classic tool (the row's Enter, or ↗ next to a switch).
pub fn open(id: &str, mode: Mode) -> Res<Value> {
    let s = find(id).ok_or_else(|| format!("unknown setting {id}"))?;
    if s.uri.starts_with("ms-settings:") {
        return crate::settings::open_uri(s.uri, mode);
    }
    let (file, args) = match s.uri.trim_start_matches("run:") {
        "envvars" => ("rundll32.exe", "sysdm.cpl,EditEnvironmentVariables"),
        "folders" => ("control.exe", "folders"),
        "credentials" => ("control.exe", "/name Microsoft.CredentialManager"),
        f if f.ends_with(".msc") => ("mmc.exe", f),
        f if f.ends_with(".cpl") => ("control.exe", f),
        f => (f, ""),
    };
    if mode == Mode::DryRun {
        return Ok(json!({"dry_run": true, "would": format!("run {file} {args}")}));
    }
    let (wf, wa) = (wide(file), wide(args));
    let r = unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(None, windows::core::w!("open"), windows::core::PCWSTR(wf.as_ptr()), if args.is_empty() { windows::core::PCWSTR::null() } else { windows::core::PCWSTR(wa.as_ptr()) }, windows::core::PCWSTR::null(), windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL)
    };
    if r.0 as isize > 32 { Ok(json!({"opened": s.uri})) } else { Err(format!("could not open {}", s.en)) }
}

/// Enter on a setting from this catalogue: a switch flips (or follows "on"/"off" typed in the query), anything
/// else opens. `open_page`: Ctrl+Enter / ↗ opens a switch's page instead.
pub fn act(id: &str, query: &str, open_page: bool, mode: Mode) -> Res<Value> {
    let s = find(id).ok_or_else(|| format!("unknown setting {id}"))?;
    if open_page || !is_toggle(id) {
        let page = if is_toggle(id) { s.uri } else { s.id };
        return open(page, mode);
    }
    // only as the last word ("accent on title bars" holds an "on" of its own)
    let last = query.split_whitespace().last().unwrap_or("");
    let on_word = last.eq_ignore_ascii_case("on") || last == "روشن";
    let off_word = last.eq_ignore_ascii_case("off") || last == "خاموش";
    let cur = toggle_state(id).unwrap_or(false);
    set_toggle(id, if on_word { true } else if off_word { false } else { !cur }, mode)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids_unique_and_valid() {
        let mut ids: Vec<&str> = PAGES.iter().chain(TOGGLES).map(|s| s.id).chain(crate::settings::CATALOG.iter().map(|s| s.id)).collect();
        let n = ids.len();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), n, "duplicate id");
        for s in PAGES.iter().chain(TOGGLES) {
            assert!(s.uri.starts_with("ms-settings:") || s.uri.starts_with("run:"), "{}", s.id);
            assert!(!s.fa.is_empty() && !s.en.is_empty());
            assert!(find(s.uri).is_some(), "the page of {} is not in the list", s.id);
        }
        assert!(PAGES.len() >= 100);
    }
    #[test]
    fn personalize_finds_personalization() {
        for q in ["personalize", "Personalise", "شخصی سازی", "شخصی‌سازی", "personalization settings", "customize"] {
            let v = search(q, 3);
            assert_eq!(v.first().map(|h| h.target.as_str()), Some("ms-settings:personalization"), "{q}: {v:?}");
        }
    }
    #[test]
    fn english_persian_and_synonyms() {
        let top = |q: &str| search(q, 1).first().map(|h| h.target.clone()).unwrap_or_default();
        assert_eq!(top("wallpaper"), "ms-settings:personalization-background");
        assert_eq!(top("پس زمینه"), "ms-settings:personalization-background");
        assert_eq!(top("change wallpaper"), "ms-settings:personalization-background");
        assert_eq!(top("تنظیمات صفحه قفل"), "ms-settings:lockscreen");
        assert_eq!(top("device manager"), "run:devmgmt.msc");
        assert_eq!(top("مدیریت دستگاه"), "run:devmgmt.msc");
        assert_eq!(top("startup apps"), "ms-settings:startupapps");
        assert_eq!(top("uninstall"), "ms-settings:appsfeatures");
        assert_eq!(top("hidden files"), "hiddenfiles");
        assert_eq!(top("environment variables"), "run:envvars");
        assert_eq!(top("notify"), "ms-settings:notifications");
        assert_eq!(search("تقویم", 3).len(), 0);
        // a sentence finds nothing by stray letters
        assert!(search("a game I had in", 3).is_empty(), "{:?}", search("a game I had in", 3));
    }
    #[test]
    fn titles_follow_the_query_language() {
        assert_eq!(search("رنگ", 1)[0].title, "رنگ‌ها");
        assert_eq!(search("colors", 1)[0].title, "Colors");
    }
    #[test]
    fn switches_are_dry_in_tests() {
        for t in TOGGLES {
            assert!(toggle_state(t.id).is_some());
            let r = set_toggle(t.id, true, Mode::DryRun).unwrap();
            assert_eq!(r["dry_run"], true);
            let r = act(t.id, "x off", false, Mode::DryRun).unwrap();
            assert!(r["would"].as_str().unwrap().contains("off"));
        }
        assert_eq!(open("run:devmgmt.msc", Mode::DryRun).unwrap()["would"], "run mmc.exe devmgmt.msc");
        assert_eq!(open("ms-settings:display", Mode::DryRun).unwrap()["dry_run"], true);
        assert!(act("ms-settings:display", "", false, Mode::DryRun).is_ok());
    }
}

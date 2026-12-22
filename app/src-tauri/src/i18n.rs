//! Texts the shell shows itself (tray menu, tray tooltip, notifications), in the language the
//! UI uses. The main window reports its language (`set_ui_language`), which already resolves
//! "same as the system" the way the rest of the UI does.

use std::sync::RwLock;

static LANGUAGE: RwLock<String> = RwLock::new(String::new());

/// Remembers the UI language; returns whether it changed.
pub fn set_language(code: &str) -> bool {
    let mut lang = LANGUAGE.write().unwrap_or_else(|e| e.into_inner());
    if *lang == code {
        return false;
    }
    *lang = code.to_string();
    true
}

/// `key` (the English text) in the UI language, with `{name}` placeholders filled in.
pub fn tr(key: &str, vars: &[(&str, &str)]) -> String {
    let lang = LANGUAGE.read().unwrap_or_else(|e| e.into_inner()).clone();
    let mut text = lookup(&lang, key).unwrap_or(key).to_string();
    for (name, value) in vars {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

fn lookup(lang: &str, key: &str) -> Option<&'static str> {
    let row = TEXTS.iter().find(|row| row[0] == key)?;
    let column = match lang {
        "cs" => 1,
        "de" => 2,
        "es" => 3,
        "fr" => 4,
        "it" => 5,
        "id" => 6,
        "ar" => 7,
        "tr" => 8,
        "zh" => 9,
        "ru" => 10,
        "vi" => 11,
        "pt" => 12,
        "ja" => 13,
        "el" => 14,
        "fa" => 15,
        "bn" => 16,
        "hy" => 17,
        "pl" => 18,
        "zh-TW" => 19,
        _ => return None,
    };
    Some(row[column])
}

/// English, Czech, German, Spanish, French, Italian, Indonesian, Arabic, Turkish, Simplified Chinese, Russian, Vietnamese, Portuguese (Brazil), Japanese, Greek, Persian, Bengali, Armenian, Polish, Traditional Chinese.
const TEXTS: &[[&str; 20]] = &[
    [
        "Open Prism",
        "Otevřít Prism",
        "Prism öffnen",
        "Abrir Prism",
        "Ouvrir Prism",
        "Apri Prism",
        "Buka Prism",
        "فتح Prism",
        "Prism'i aç",
        "打开 Prism",
        "Открыть Prism",
        "Mở Prism",
        "Abrir Prism",
        "Prism を開く",
        "Άνοιγμα Prism",
        "باز کردن Prism",
        "Prism খুলুন",
        "Բացել Prism-ը",
        "Otwórz Prism",
        "開啟 Prism",
    ],
    [
        "Add URL…",
        "Přidat adresu…",
        "URL hinzufügen…",
        "Añadir URL…",
        "Ajouter une URL…",
        "Aggiungi URL…",
        "Tambah URL…",
        "إضافة رابط…",
        "URL ekle…",
        "添加 URL…",
        "Добавить URL…",
        "Thêm URL…",
        "Adicionar URL…",
        "URL を追加…",
        "Προσθήκη URL…",
        "افزودن نشانی…",
        "URL যোগ করুন…",
        "Ավելացնել URL…",
        "Dodaj adres URL…",
        "新增 URL…",
    ],
    [
        "Pause all",
        "Pozastavit vše",
        "Alle pausieren",
        "Pausar todo",
        "Tout suspendre",
        "Metti tutto in pausa",
        "Jeda semua",
        "إيقاف الكل مؤقتًا",
        "Tümünü duraklat",
        "全部暂停",
        "Приостановить все",
        "Tạm dừng tất cả",
        "Pausar tudo",
        "すべて一時停止",
        "Παύση όλων",
        "توقف موقت همه",
        "সবগুলোতে বিরতি দিন",
        "Դադարեցնել բոլորը",
        "Wstrzymaj wszystkie",
        "全部暫停",
    ],
    [
        "Resume all",
        "Obnovit vše",
        "Alle fortsetzen",
        "Reanudar todo",
        "Tout reprendre",
        "Riprendi tutto",
        "Lanjutkan semua",
        "استئناف الكل",
        "Tümünü sürdür",
        "全部继续",
        "Продолжить все",
        "Tiếp tục tất cả",
        "Retomar tudo",
        "すべて再開",
        "Συνέχιση όλων",
        "ادامه همه",
        "সব আবার শুরু করুন",
        "Շարունակել բոլորը",
        "Wznów wszystkie",
        "全部繼續",
    ],
    [
        "Speed limiter",
        "Omezení rychlosti",
        "Geschwindigkeitslimit",
        "Limitador de velocidad",
        "Limiteur de vitesse",
        "Limitatore di velocità",
        "Pembatas kecepatan",
        "محدد السرعة",
        "Hız sınırlayıcı",
        "限速",
        "Ограничитель скорости",
        "Giới hạn tốc độ",
        "Limitador de velocidade",
        "速度制限",
        "Περιορισμός ταχύτητας",
        "محدودکننده سرعت",
        "গতিসীমা",
        "Արագության սահմանափակիչ",
        "Ogranicznik prędkości",
        "限速",
    ],
    [
        "Mini window",
        "Mini okno",
        "Mini-Fenster",
        "Mini ventana",
        "Mini-fenêtre",
        "Mini finestra",
        "Jendela mini",
        "نافذة مصغرة",
        "Mini pencere",
        "迷你窗口",
        "Мини-окно",
        "Cửa sổ thu gọn",
        "Minijanela",
        "ミニウィンドウ",
        "Μικρό παράθυρο",
        "پنجره کوچک",
        "মিনি উইন্ডো",
        "Փոքր պատուհան",
        "Miniokno",
        "迷你視窗",
    ],
    [
        "Drop zone",
        "Odkládací zóna",
        "Ablagezone",
        "Zona para soltar",
        "Zone de dépôt",
        "Area di rilascio",
        "Zona lepas",
        "منطقة الإفلات",
        "Bırakma alanı",
        "拖放区",
        "Зона перетаскивания",
        "Vùng kéo thả",
        "Área de soltar",
        "ドロップゾーン",
        "Ζώνη απόθεσης",
        "ناحیه رهاسازی",
        "ড্রপ জোন",
        "Քաշելու գոտի",
        "Strefa upuszczania",
        "拖放區",
    ],
    [
        "Hide tray icon",
        "Skrýt ikonu",
        "Symbol ausblenden",
        "Ocultar el icono",
        "Masquer l’icône",
        "Nascondi l’icona",
        "Sembunyikan ikon",
        "إخفاء الأيقونة",
        "Simgeyi gizle",
        "隐藏托盘图标",
        "Скрыть значок в трее",
        "Ẩn biểu tượng khay hệ thống",
        "Ocultar ícone da bandeja",
        "トレイアイコンを隠す",
        "Απόκρυψη εικονιδίου περιοχής ειδοποιήσεων",
        "پنهان کردن آیکون سینی سیستم",
        "ট্রে আইকন লুকান",
        "Թաքցնել ծանուցումների տարածքի պատկերակը",
        "Ukryj ikonę w zasobniku",
        "隱藏托盤圖示",
    ],
    [
        "Hide menu bar icon",
        "Skrýt ikonu v řádku nabídek",
        "Menüleisten-Symbol ausblenden",
        "Ocultar el icono de la barra de menús",
        "Masquer l’icône de la barre des menus",
        "Nascondi l’icona della barra dei menu",
        "Sembunyikan ikon bilah menu",
        "إخفاء أيقونة شريط القوائم",
        "Menü çubuğundaki simgeyi gizle",
        "隐藏菜单栏图标",
        "Скрыть значок в строке меню",
        "Ẩn biểu tượng thanh menu",
        "Ocultar ícone da barra de menus",
        "メニューバーアイコンを隠す",
        "Απόκρυψη εικονιδίου γραμμής μενού",
        "پنهان کردن آیکون نوار منو",
        "মেনু বারের আইকন লুকান",
        "Թաքցնել ընտրացանկի տողի պատկերակը",
        "Ukryj ikonę na pasku menu",
        "隱藏選單欄圖示",
    ],
    [
        "Quit Prism",
        "Ukončit Prism",
        "Prism beenden",
        "Salir de Prism",
        "Quitter Prism",
        "Esci da Prism",
        "Keluar dari Prism",
        "إنهاء Prism",
        "Prism'den çık",
        "退出 Prism",
        "Выйти из Prism",
        "Thoát Prism",
        "Sair do Prism",
        "Prism を終了",
        "Έξοδος από το Prism",
        "خروج از Prism",
        "Prism বন্ধ করুন",
        "Փակել Prism-ը",
        "Zakończ Prism",
        "退出 Prism",
    ],
    [
        "Prism — idle",
        "Prism — nic se nestahuje",
        "Prism — inaktiv",
        "Prism — inactivo",
        "Prism — inactif",
        "Prism — inattivo",
        "Prism — diam",
        "Prism — خامل",
        "Prism — boşta",
        "Prism — 空闲",
        "Prism — ничего не скачивается",
        "Prism — đang rảnh",
        "Prism — ocioso",
        "Prism — 待機中",
        "Prism — σε αδράνεια",
        "Prism — آماده به کار",
        "Prism — নিষ্ক্রিয়",
        "Prism — սպասման մեջ",
        "Prism — bezczynny",
        "Prism — 空閒",
    ],
    [
        "Prism — {count} downloading · {speed}",
        "Prism — stahuje se: {count} · {speed}",
        "Prism — {count} aktiv · {speed}",
        "Prism — {count} descargando · {speed}",
        "Prism — {count} en cours · {speed}",
        "Prism — {count} in download · {speed}",
        "Prism — {count} mengunduh · {speed}",
        "Prism — {count} قيد التنزيل · {speed}",
        "Prism — {count} indiriliyor · {speed}",
        "Prism — {count} 个正在下载 · {speed}",
        "Prism — скачивается {count} · {speed}",
        "Prism — {count} đang tải · {speed}",
        "Prism — {count} baixando · {speed}",
        "Prism — {count} 件ダウンロード中 · {speed}",
        "Prism — λήψεις σε εξέλιξη: {count} · {speed}",
        "Prism — {count} در حال دانلود · {speed}",
        "Prism — {count}টি ডাউনলোড হচ্ছে · {speed}",
        "Prism — ներբեռնվում է՝ {count} · {speed}",
        "Prism — w trakcie: {count} · {speed}",
        "Prism — {count} 個正在下載 · {speed}",
    ],
    [
        "Download added",
        "Stahování přidáno",
        "Download hinzugefügt",
        "Descarga añadida",
        "Téléchargement ajouté",
        "Download aggiunto",
        "Unduhan ditambahkan",
        "تمت إضافة التنزيل",
        "İndirme eklendi",
        "已添加下载",
        "Скачивание добавлено",
        "Đã thêm mục tải xuống",
        "Download adicionado",
        "ダウンロードを追加しました",
        "Η λήψη προστέθηκε",
        "دانلود اضافه شد",
        "ডাউনলোড যোগ করা হয়েছে",
        "Ներբեռնումն ավելացվեց",
        "Dodano pobieranie",
        "已新增下載",
    ],
    [
        "Download complete",
        "Stahování dokončeno",
        "Download abgeschlossen",
        "Descarga completada",
        "Téléchargement terminé",
        "Download completato",
        "Unduhan selesai",
        "اكتمل التنزيل",
        "İndirme tamamlandı",
        "下载完成",
        "Скачивание завершено",
        "Tải xuống hoàn tất",
        "Download concluído",
        "ダウンロード完了",
        "Η λήψη ολοκληρώθηκε",
        "دانلود کامل شد",
        "ডাউনলোড সম্পন্ন",
        "Ներբեռնումն ավարտվեց",
        "Pobieranie ukończone",
        "下載完成",
    ],
    [
        "Download failed",
        "Stahování selhalo",
        "Download fehlgeschlagen",
        "La descarga ha fallado",
        "Échec du téléchargement",
        "Download non riuscito",
        "Unduhan gagal",
        "فشل التنزيل",
        "İndirme başarısız oldu",
        "下载失败",
        "Не удалось скачать",
        "Tải xuống thất bại",
        "Falha no download",
        "ダウンロードに失敗しました",
        "Η λήψη απέτυχε",
        "دانلود ناموفق بود",
        "ডাউনলোড ব্যর্থ হয়েছে",
        "Ներբեռնումը ձախողվեց",
        "Pobieranie nie powiodło się",
        "下載失敗",
    ],
    [
        "Queue finished",
        "Fronta dokončena",
        "Warteschlange abgeschlossen",
        "Cola terminada",
        "File d’attente terminée",
        "Coda completata",
        "Antrean selesai",
        "انتهت قائمة الانتظار",
        "Kuyruk tamamlandı",
        "队列已完成",
        "Очередь завершена",
        "Hàng đợi đã hoàn tất",
        "Fila concluída",
        "キュー完了",
        "Η ουρά αναμονής ολοκληρώθηκε",
        "صف به پایان رسید",
        "কিউ শেষ",
        "Հերթն ավարտվեց",
        "Kolejka zakończona",
        "佇列已完成",
    ],
    [
        "{name} has no more downloads.",
        "Ve frontě {name} už nic nezbývá.",
        "{name} hat keine Downloads mehr.",
        "{name} no tiene más descargas.",
        "{name} n’a plus de téléchargements.",
        "{name} non ha altri download.",
        "{name} tidak punya unduhan lagi.",
        "لم يعد في {name} أي تنزيلات.",
        "{name} için başka indirme kalmadı.",
        "队列“{name}”中已没有待下载的项目。",
        "В очереди «{name}» больше ничего не осталось.",
        "{name} không còn mục tải nào nữa.",
        "A fila {name} não tem mais downloads.",
        "「{name}」のダウンロードがすべて完了しました。",
        "Δεν απομένουν λήψεις στην ουρά αναμονής «{name}».",
        "دیگر دانلودی در صف «{name}» باقی نمانده است.",
        "‘{name}’ কিউতে আর কোনো ডাউনলোড নেই।",
        "«{name}» հերթում այլևս ներբեռնումներ չկան։",
        "{name}: nie ma już nic do pobrania.",
        "佇列“{name}”中已沒有待下載的專案。",
    ],
    [
        "Added to the list",
        "Přidáno do seznamu",
        "Zur Liste hinzugefügt",
        "Añadido a la lista",
        "Ajouté à la liste",
        "Aggiunto all’elenco",
        "Ditambahkan ke daftar",
        "أضيف إلى القائمة",
        "Listeye eklendi",
        "已添加到列表",
        "Добавлено в список",
        "Đã thêm vào danh sách",
        "Adicionado à lista",
        "一覧に追加しました",
        "Προστέθηκε στη λίστα",
        "به فهرست اضافه شد",
        "তালিকায় যোগ করা হয়েছে",
        "Ավելացվեց ցանկին",
        "Dodano do listy",
        "已新增到列表",
    ],
    [
        "Downloading in the browser",
        "Stahuje se v prohlížeči",
        "Download im Browser",
        "Descargando en el navegador",
        "Téléchargement dans le navigateur",
        "Download nel browser",
        "Mengunduh di browser",
        "يجري التنزيل في المتصفح",
        "Tarayıcıda indiriliyor",
        "正在浏览器中下载",
        "Скачивается в браузере",
        "Đang tải trong trình duyệt",
        "Baixando no navegador",
        "ブラウザーでダウンロード中",
        "Λήψη στο πρόγραμμα περιήγησης",
        "در حال دانلود در مرورگر",
        "ব্রাউজারে ডাউনলোড হচ্ছে",
        "Ներբեռնվում է դիտարկիչում",
        "Pobiera przeglądarka",
        "正在瀏覽器中下載",
    ],
    [
        "{host} lets only a web browser download this file, so the browser is downloading it.",
        "{host} pouští stahování jen webovému prohlížeči, takže soubor stahuje prohlížeč.",
        "{host} lässt nur Webbrowser diese Datei herunterladen, daher lädt der Browser sie herunter.",
        "{host} solo deja descargar este archivo a un navegador web, así que lo descarga el navegador.",
        "{host} ne laisse qu’un navigateur web télécharger ce fichier, c’est donc le navigateur qui le télécharge.",
        "{host} permette di scaricare questo file solo a un browser web, quindi lo sta scaricando il browser.",
        "{host} hanya mengizinkan browser web mengunduh file ini, jadi browser yang mengunduhnya.",
        "يسمح {host} لمتصفح الويب فقط بتنزيل هذا الملف، لذا يتولى المتصفح تنزيله.",
        "{host} bu dosyanın yalnızca bir web tarayıcısıyla indirilmesine izin veriyor, bu yüzden dosyayı tarayıcı indiriyor.",
        "{host} 只允许网页浏览器下载此文件，因此改由浏览器下载。",
        "{host} разрешает скачивать этот файл только веб-браузеру, поэтому его скачивает браузер.",
        "{host} chỉ cho phép trình duyệt web tải tệp này, nên trình duyệt đang đảm nhận việc tải xuống.",
        "{host} só permite baixar este arquivo pelo navegador, então ele está sendo baixado por lá.",
        "{host} はブラウザーからのみこのファイルのダウンロードを許可しているため、ブラウザーでダウンロードしています。",
        "Ο ιστότοπος {host} επιτρέπει τη λήψη αυτού του αρχείου μόνο μέσω προγράμματος περιήγησης. Η λήψη γίνεται εκεί.",
        "{host} فقط به مرورگر وب اجازه دانلود این فایل را می‌دهد، بنابراین مرورگر آن را دانلود می‌کند.",
        "{host} শুধু ওয়েব ব্রাউজার দিয়ে এই ফাইল ডাউনলোড করতে দেয়। তাই ফাইলটি ব্রাউজারে ডাউনলোড হচ্ছে।",
        "{host} կայքը թույլ է տալիս այս ֆայլը ներբեռնել միայն վեբ դիտարկիչով, ուստի այն ներբեռնում է դիտարկիչը։",
        "{host} pozwala pobrać ten plik tylko przeglądarce, więc pobiera go przeglądarka.",
        "{host} 只允許網頁瀏覽器下載此檔案，因此改由瀏覽器下載。",
    ],
    [
        "Conversion finished",
        "Převod dokončen",
        "Umwandlung abgeschlossen",
        "Conversión terminada",
        "Conversion terminée",
        "Conversione completata",
        "Konversi selesai",
        "اكتمل التحويل",
        "Dönüştürme tamamlandı",
        "转换完成",
        "Преобразование завершено",
        "Chuyển đổi hoàn tất",
        "Conversão concluída",
        "変換が完了しました",
        "Η μετατροπή ολοκληρώθηκε",
        "تبدیل به پایان رسید",
        "রূপান্তর সম্পন্ন",
        "Փոխարկումն ավարտվեց",
        "Konwersja zakończona",
        "轉換完成",
    ],
    [
        "Smaller file ready",
        "Menší soubor je hotový",
        "Kleinere Datei ist fertig",
        "Archivo más pequeño listo",
        "Fichier allégé prêt",
        "File più leggero pronto",
        "File yang lebih kecil sudah siap",
        "الملف الأصغر جاهز",
        "Küçültülmüş dosya hazır",
        "缩小后的文件已就绪",
        "Уменьшенный файл готов",
        "Đã giảm dung lượng tệp xong",
        "Arquivo reduzido pronto",
        "サイズの縮小が完了しました",
        "Το μικρότερο αρχείο είναι έτοιμο",
        "فایل کم‌حجم‌تر آماده است",
        "ছোট ফাইল প্রস্তুত",
        "Փոքրացված ֆայլը պատրաստ է",
        "Mniejszy plik jest gotowy",
        "縮小後的檔案已就緒",
    ],
    [
        "ZIP file ready",
        "Soubor ZIP je hotový",
        "ZIP-Datei ist fertig",
        "Archivo ZIP listo",
        "Fichier ZIP prêt",
        "File ZIP pronto",
        "File ZIP sudah siap",
        "ملف ZIP جاهز",
        "ZIP dosyası hazır",
        "ZIP 文件已就绪",
        "Файл ZIP готов",
        "Tệp ZIP đã sẵn sàng",
        "Arquivo ZIP pronto",
        "ZIP ファイルを作成しました",
        "Το αρχείο ZIP είναι έτοιμο",
        "فایل ZIP آماده است",
        "ZIP ফাইল প্রস্তুত",
        "ZIP ֆայլը պատրաստ է",
        "Plik ZIP jest gotowy",
        "ZIP 檔案已就緒",
    ],
    [
        "Conversion failed",
        "Převod se nezdařil",
        "Umwandlung fehlgeschlagen",
        "La conversión falló",
        "Échec de la conversion",
        "Conversione non riuscita",
        "Konversi gagal",
        "فشل التحويل",
        "Dönüştürme başarısız oldu",
        "转换失败",
        "Преобразование не удалось",
        "Chuyển đổi thất bại",
        "Falha na conversão",
        "変換に失敗しました",
        "Η μετατροπή απέτυχε",
        "تبدیل ناموفق بود",
        "রূপান্তর ব্যর্থ হয়েছে",
        "Փոխարկումը ձախողվեց",
        "Konwersja nie powiodła się",
        "轉換失敗",
    ],
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_keeps_the_placeholders() {
        let names = |s: &str| {
            let mut v: Vec<String> = s
                .split('{')
                .skip(1)
                .filter_map(|p| p.split_once('}').map(|(n, _)| n.to_string()))
                .collect();
            v.sort();
            v
        };
        for row in TEXTS {
            for text in &row[1..] {
                assert_eq!(names(text), names(row[0]), "{text}");
                assert!(!text.trim().is_empty());
            }
        }
    }

    #[test]
    fn translates_and_falls_back_to_english() {
        set_language("cs");
        assert_eq!(tr("Pause all", &[]), "Pozastavit vše");
        assert_eq!(
            tr("{name} has no more downloads.", &[("name", "Noc")]),
            "Ve frontě Noc už nic nezbývá."
        );
        assert_eq!(tr("Something new", &[]), "Something new");
        set_language("tr");
        assert_eq!(tr("Open Prism", &[]), "Prism'i aç");
        set_language("de");
        assert_eq!(tr("Conversion finished", &[]), "Umwandlung abgeschlossen");
        set_language("zh");
        assert_eq!(tr("Pause all", &[]), "全部暂停");
        assert_eq!(
            tr("{name} has no more downloads.", &[("name", "夜间")]),
            "队列“夜间”中已没有待下载的项目。"
        );
        set_language("ru");
        assert_eq!(tr("Pause all", &[]), "Приостановить все");
        assert_eq!(
            tr("{name} has no more downloads.", &[("name", "Ночь")]),
            "В очереди «Ночь» больше ничего не осталось."
        );
        set_language("vi");
        assert_eq!(tr("Pause all", &[]), "Tạm dừng tất cả");
        assert_eq!(
            tr("{name} has no more downloads.", &[("name", "Ban đêm")]),
            "Ban đêm không còn mục tải nào nữa."
        );
        set_language("pt");
        assert_eq!(tr("Pause all", &[]), "Pausar tudo");
        assert_eq!(
            tr("{name} has no more downloads.", &[("name", "Noite")]),
            "A fila Noite não tem mais downloads."
        );
        set_language("el");
        assert_eq!(tr("Pause all", &[]), "Παύση όλων");
        assert_eq!(
            tr("{name} has no more downloads.", &[("name", "Νύχτα")]),
            "Δεν απομένουν λήψεις στην ουρά αναμονής «Νύχτα»."
        );
        set_language("fa");
        assert_eq!(tr("Pause all", &[]), "توقف موقت همه");
        assert_eq!(
            tr("{name} has no more downloads.", &[("name", "شبانه")]),
            "دیگر دانلودی در صف «شبانه» باقی نمانده است."
        );
        set_language("bn");
        assert_eq!(tr("Pause all", &[]), "সবগুলোতে বিরতি দিন");
        assert_eq!(
            tr("{name} has no more downloads.", &[("name", "রাত")]),
            "‘রাত’ কিউতে আর কোনো ডাউনলোড নেই।"
        );
        set_language("hy");
        assert_eq!(tr("Pause all", &[]), "Դադարեցնել բոլորը");
        assert_eq!(
            tr("{name} has no more downloads.", &[("name", "Գիշեր")]),
            "«Գիշեր» հերթում այլևս ներբեռնումներ չկան։"
        );
        set_language("pl");
        assert_eq!(tr("Pause all", &[]), "Wstrzymaj wszystkie");
        assert_eq!(
            tr("{name} has no more downloads.", &[("name", "Noc")]),
            "Noc: nie ma już nic do pobrania."
        );
        set_language("zh-TW");
        assert_eq!(tr("Pause all", &[]), "全部暫停");
        set_language("en");
        assert_eq!(tr("Pause all", &[]), "Pause all");
        set_language("ja");
        assert_eq!(tr("Pause all", &[]), "すべて一時停止");
        assert_eq!(
            tr("{name} has no more downloads.", &[("name", "夜間")]),
            "「夜間」のダウンロードがすべて完了しました。"
        );
    }
}

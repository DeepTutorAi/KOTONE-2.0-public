//! Text the backend shows outside the webview (the tray, native dialogs and the setup
//! window title), in the UI language saved in `app_settings` key `ui_language`. The
//! wording follows the Control Center's own terms in `src/i18n.js`.

use crate::translator::cache::UiLanguage;

/// Declares every native text once, with its Thai and English wording side by side, so
/// no entry can lack either language.
macro_rules! native_texts {
    ($($key:ident => $thai:literal, $english:literal;)+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum NativeText {
            $($key,)+
        }

        impl NativeText {
            #[cfg(test)]
            const ALL: &'static [Self] = &[$(Self::$key,)+];

            /// Thai, then English.
            const fn texts(self) -> (&'static str, &'static str) {
                match self {
                    $(Self::$key => ($thai, $english),)+
                }
            }
        }
    };
}

native_texts! {
    TrayOpen => "เปิด Kotone", "Open Kotone";
    TrayPause => "หยุดการแปลชั่วคราว", "Pause translation";
    TrayQuit => "ออก", "Quit";
    TrayTranslating => "กำลังแปล", "translating";
    QuitConfirmTitle => "ออกจาก Kotone หรือไม่", "Quit Kotone?";
    QuitConfirmMessage =>
        "กำลังแปลอยู่ จะออกและหยุดการแปลหรือไม่ งานที่แปลแล้วถูกบันทึกไว้ กลับมาแปลต่อภายหลังได้",
        "A translation is running. Quit and stop it? Your progress is saved and you can resume later.";
    QuitConfirmQuit => "ออก", "Quit";
    QuitConfirmCancel => "ยกเลิก", "Cancel";
    QuitBusyTitle => "Kotone กำลังทำงาน", "Kotone is busy";
    QuitBusyMessage =>
        "Kotone กำลังแก้ไฟล์ของเกมอยู่ รอให้เสร็จก่อนแล้วค่อยออก เพื่อไม่ให้ไฟล์เกมถูกแก้ค้างไว้ครึ่งทาง",
        "Kotone is changing a game's files. Quit after it finishes, so the game is not left half-changed.";
    QuitBusyOk => "ตกลง", "OK";
    PickGameExecutableTitle => "เลือกไฟล์ .exe ของเกม", "Choose the game's .exe file";
    PickGameExecutableFilter => "โปรแกรม (.exe)", "Programs (.exe)";
    PickGameFolderTitle => "เลือกโฟลเดอร์เกม", "Choose the game folder";
    PickCoverImageTitle => "เลือกภาพปก", "Choose a cover image";
    PickCoverImageFilter => "รูปภาพ", "Images";
    PickColabResultTitle => "เลือกไฟล์คำแปลจาก Colab", "Choose the translation file from Colab";
    PickColabResultFilter => "ไฟล์คำแปลของ Kotone (.json)", "Kotone translation files (.json)";
    SetupWindowTitle => "Kotone - ตั้งค่า AI ในเครื่อง", "Kotone - Local AI Setup";
}

impl NativeText {
    pub(crate) fn text(self, language: UiLanguage) -> &'static str {
        let (thai, english) = self.texts();
        match language {
            UiLanguage::Th => thai,
            UiLanguage::En => english,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_thai_script(text: &str) -> bool {
        text.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c))
    }

    #[test]
    fn every_native_text_has_thai_and_english_wording() {
        assert!(!NativeText::ALL.is_empty());
        for &entry in NativeText::ALL {
            let thai = entry.text(UiLanguage::Th);
            let english = entry.text(UiLanguage::En);
            assert!(
                has_thai_script(thai),
                "{entry:?} needs Thai wording: {thai}"
            );
            assert!(
                !english.trim().is_empty() && !has_thai_script(english),
                "{entry:?} needs English wording: {english}"
            );
        }
    }

    #[test]
    fn the_quit_question_buttons_differ_in_both_languages() {
        // The dialog plugin tells the answer apart by the label of the pressed button.
        for language in [UiLanguage::Th, UiLanguage::En] {
            assert_ne!(
                NativeText::QuitConfirmQuit.text(language),
                NativeText::QuitConfirmCancel.text(language)
            );
        }
    }

    #[test]
    fn the_default_language_shows_thai() {
        assert_eq!(
            NativeText::TrayOpen.text(UiLanguage::default()),
            "เปิด Kotone"
        );
        assert_eq!(NativeText::TrayOpen.text(UiLanguage::En), "Open Kotone");
    }
}

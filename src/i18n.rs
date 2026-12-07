//! Interface text in English, Traditional Chinese and Japanese.
//! To add a language: add a variant, a table, and a line in `Lang::ALL`.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    En,
    ZhTw,
    Ja,
}

impl Lang {
    pub const ALL: [Lang; 3] = [Lang::En, Lang::ZhTw, Lang::Ja];

    pub fn code(self) -> &'static str {
        match self {
            Lang::En => "en",
            Lang::ZhTw => "zh-TW",
            Lang::Ja => "ja",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Lang::En => "English",
            Lang::ZhTw => "繁體中文",
            Lang::Ja => "日本語",
        }
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        Lang::ALL.into_iter().find(|l| l.code() == code)
    }

    /// From the saved choice, else the system language, else English.
    pub fn detect(saved: Option<&str>) -> Lang {
        if let Some(lang) = saved.and_then(Lang::from_code) {
            return lang;
        }
        let sys = sys_locale::get_locale().unwrap_or_default().to_lowercase();
        if sys.starts_with("zh") {
            Lang::ZhTw
        } else if sys.starts_with("ja") {
            Lang::Ja
        } else {
            Lang::En
        }
    }

    fn table(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Lang::En => EN,
            Lang::ZhTw => ZH_TW,
            Lang::Ja => JA,
        }
    }

    /// Looks a key up, falling back to English, then to the key itself.
    pub fn t(self, key: &'static str) -> &'static str {
        let find = |table: &'static [(&'static str, &'static str)]| {
            table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
        };
        find(self.table()).or_else(|| find(EN)).unwrap_or(key)
    }

    /// Like `t`, replacing `{name}` placeholders.
    pub fn tf(self, key: &'static str, vars: &[(&str, &str)]) -> String {
        vars.iter()
            .fold(self.t(key).to_string(), |s, (k, v)| s.replace(&format!("{{{k}}}"), v))
    }

    /// Turns a backend error code ("timeout", "device:PARAM NG", ...) into text.
    pub fn error(self, code: &str) -> String {
        let (head, tail) = code.split_once(':').unwrap_or((code, ""));
        match head {
            "device" => self.tf("e_device", &[("ret", tail)]),
            "cloud_failed" => self.tf("e_cloud_failed", &[("err", &self.error(tail))]),
            "keyring" => self.tf("e_keyring", &[("err", tail)]),
            "bad_host" => self.t("e_bad_host").into(),
            "timeout" => self.t("e_timeout").into(),
            "unreachable" => self.t("e_unreachable").into(),
            "bad_response" => self.t("e_bad_response").into(),
            "no_cloud" => self.t("e_no_cloud").into(),
            "bad_account" => self.t("e_bad_account").into(),
            "no_cloud_pw" => self.t("e_no_password").into(),
            "bad_path" => self.t("e_bad_path").into(),
            "" => self.t("e_unknown").into(),
            _ => code.into(),
        }
    }
}

const EN: &[(&str, &str)] = &[
    ("app_name", "Daikin Menubar Remote (unofficial)"),
    ("scan", "Scan"),
    ("add", "Add"),
    ("save", "Save"),
    ("send", "Send"),
    ("copy", "Copy"),
    ("copied", "Copied"),
    ("diag", "Diagnostics"),
    ("ip_placeholder", "or enter an IP, e.g. 192.168.1.50"),
    ("no_devices", "No unit yet. Press “Scan”."),
    ("power_on", "Running · tap to turn off"),
    ("power_off", "Off · tap to turn on"),
    ("indoor", "Indoor"),
    ("outdoor", "Outdoor"),
    ("humidity", "Humidity"),
    ("h_mode", "MODE"),
    ("h_fan", "FAN SPEED"),
    ("h_swing", "SWING"),
    ("m_auto", "Auto"),
    ("m_cool", "Cool"),
    ("m_dry", "Dry"),
    ("m_heat", "Heat"),
    ("m_fan", "Fan"),
    ("f_auto", "Auto"),
    ("f_quiet", "Quiet"),
    ("s_off", "Off"),
    ("s_vertical", "Up/down"),
    ("s_horizontal", "Left/right"),
    ("s_both", "Both"),
    ("via_local", "Local network"),
    ("via_local_test", "Local network · tap to view through the cloud"),
    ("via_local_setup", "Local network · tap to set up away-from-home viewing"),
    ("via_cloud", "☁ Via cloud"),
    ("via_cloud_back", " · tap to go back to automatic"),
    ("via_offline", "Not reachable on the local network · tap to sign in to the cloud"),
    ("cloud_readonly", "Through the cloud the status can be viewed but not changed. Use the local network (or a VPN to home) to control the unit."),
    ("cloud_link", "Away from home? Sign in to the cloud"),
    ("cloud_signed", "☁ Signed in to the cloud ({id}) · sign out"),
    ("cloud_signout_confirm", "Tap again to sign out"),
    ("signed_out", "Signed out of the cloud"),
    ("h_cloud", "AWAY-FROM-HOME SIGN-IN"),
    ("cloud_id", "Out-of-home account ID"),
    ("cloud_pw", "Out-of-home password"),
    ("verifying", "Checking with the cloud…"),
    ("cloud_done", "Signed in to the cloud"),
    ("setup_failed", "Sign-in failed: {err}"),
    ("scanning", "Scanning the local network…"),
    ("found_n", "Found {n}"),
    ("found_none", "Nothing found. Make sure this computer and the unit share a network, or enter the IP."),
    ("connecting", "Connecting…"),
    ("cannot_reach", "Cannot reach {host}: {err}"),
    ("add_failed", "Cannot reach {host}. Check the IP."),
    ("set_failed", "Could not apply: {err}"),
    ("pin_title", "Keep the panel open and where you put it"),
    ("pinned_on", "Pinned: the panel stays open"),
    ("pinned_off", "Unpinned: the panel hides when you click elsewhere"),
    ("remove_title", "Remove this unit"),
    ("tray_quit", "Quit"),
    ("e_bad_host", "not a valid IP address"),
    ("e_timeout", "timed out"),
    ("e_unreachable", "no connection"),
    ("e_bad_response", "unreadable response"),
    ("e_no_cloud", "cloud is not set up"),
    ("e_bad_account", "wrong account or password"),
    ("e_no_password", "the saved password is no longer available; please sign in again"),
    ("e_bad_path", "the request must start with /"),
    ("e_device", "the unit answered “{ret}”"),
    ("e_cloud_failed", "local network unreachable, and cloud failed ({err})"),
    ("e_keyring", "cannot use the system keychain ({err})"),
    ("e_unknown", "unknown error"),
];

const ZH_TW: &[(&str, &str)] = &[
    ("app_name", "大金選單列遙控器（非官方）"),
    ("scan", "搜尋"),
    ("add", "加入"),
    ("save", "儲存"),
    ("send", "送出"),
    ("copy", "複製"),
    ("copied", "已複製"),
    ("diag", "診斷"),
    ("ip_placeholder", "或手動輸入 IP，例如 192.168.1.50"),
    ("no_devices", "尚未加入冷氣，請按「搜尋」"),
    ("power_on", "運轉中 · 點此關機"),
    ("power_off", "已關機 · 點此開機"),
    ("indoor", "室內"),
    ("outdoor", "室外"),
    ("humidity", "濕度"),
    ("h_mode", "模式"),
    ("h_fan", "風量"),
    ("h_swing", "風向擺動"),
    ("m_auto", "自動"),
    ("m_cool", "冷氣"),
    ("m_dry", "除濕"),
    ("m_heat", "暖氣"),
    ("m_fan", "送風"),
    ("f_auto", "自動"),
    ("f_quiet", "靜音"),
    ("s_off", "固定"),
    ("s_vertical", "上下"),
    ("s_horizontal", "左右"),
    ("s_both", "立體"),
    ("via_local", "區網連線"),
    ("via_local_test", "區網連線 · 點此改用雲端查看"),
    ("via_local_setup", "區網連線 · 點此設定出門查看"),
    ("via_cloud", "☁ 透過雲端連線"),
    ("via_cloud_back", " · 點此改回自動"),
    ("via_offline", "區網連不上 · 點此登入雲端"),
    ("cloud_readonly", "透過雲端只能查看狀態、無法控制。要控制請在區網內，或用 VPN 連回家。"),
    ("cloud_link", "不在家？登入雲端"),
    ("cloud_signed", "☁ 已登入雲端（{id}）· 登出"),
    ("cloud_signout_confirm", "再點一次確定登出"),
    ("signed_out", "已登出雲端"),
    ("h_cloud", "出門查看登入"),
    ("cloud_id", "外出遙控帳號"),
    ("cloud_pw", "外出遙控密碼"),
    ("verifying", "向雲端驗證中…"),
    ("cloud_done", "已登入雲端"),
    ("setup_failed", "登入失敗：{err}"),
    ("scanning", "搜尋區域網路中…"),
    ("found_n", "找到 {n} 台"),
    ("found_none", "沒找到。請確認電腦和冷氣在同一個網路，或手動輸入 IP"),
    ("connecting", "連線中…"),
    ("cannot_reach", "連不上 {host}：{err}"),
    ("add_failed", "連不上 {host}，請確認 IP"),
    ("set_failed", "設定失敗：{err}"),
    ("pin_title", "釘住：面板保持開啟並留在原位"),
    ("pinned_on", "已釘住：面板會一直開著"),
    ("pinned_off", "已取消釘住：點別處會自動收起"),
    ("remove_title", "移除這台"),
    ("tray_quit", "結束"),
    ("e_bad_host", "IP 格式不正確"),
    ("e_timeout", "連線逾時"),
    ("e_unreachable", "無法連線"),
    ("e_bad_response", "回應讀取失敗"),
    ("e_no_cloud", "尚未設定雲端"),
    ("e_bad_account", "帳號或密碼不正確"),
    ("e_no_password", "找不到儲存的密碼，請重新登入一次"),
    ("e_bad_path", "請求必須以 / 開頭"),
    ("e_device", "冷氣回應「{ret}」"),
    ("e_cloud_failed", "區網連不上，雲端也失敗（{err}）"),
    ("e_keyring", "無法存取系統鑰匙圈（{err}）"),
    ("e_unknown", "未知錯誤"),
];

const JA: &[(&str, &str)] = &[
    ("app_name", "ダイキン メニューバーリモコン（非公式）"),
    ("scan", "検索"),
    ("add", "追加"),
    ("save", "保存"),
    ("send", "送信"),
    ("copy", "コピー"),
    ("copied", "コピーしました"),
    ("diag", "診断"),
    ("ip_placeholder", "または IP を入力（例: 192.168.1.50）"),
    ("no_devices", "エアコン未登録です。「検索」を押してください"),
    ("power_on", "運転中 · タップで停止"),
    ("power_off", "停止中 · タップで運転"),
    ("indoor", "室内"),
    ("outdoor", "室外"),
    ("humidity", "湿度"),
    ("h_mode", "運転モード"),
    ("h_fan", "風量"),
    ("h_swing", "風向スイング"),
    ("m_auto", "自動"),
    ("m_cool", "冷房"),
    ("m_dry", "除湿"),
    ("m_heat", "暖房"),
    ("m_fan", "送風"),
    ("f_auto", "自動"),
    ("f_quiet", "しずか"),
    ("s_off", "停止"),
    ("s_vertical", "上下"),
    ("s_horizontal", "左右"),
    ("s_both", "上下左右"),
    ("via_local", "ローカル接続"),
    ("via_local_test", "ローカル接続 · タップでクラウド表示"),
    ("via_local_setup", "ローカル接続 · タップで外出先表示を設定"),
    ("via_cloud", "☁ クラウド経由"),
    ("via_cloud_back", " · タップで自動に戻す"),
    ("via_offline", "ローカル接続不可 · タップでクラウドにログイン"),
    ("cloud_readonly", "クラウド経由では状態の表示のみで、操作はできません。操作はローカル接続（または自宅への VPN）で行ってください。"),
    ("cloud_link", "外出先ですか？クラウドにログイン"),
    ("cloud_signed", "☁ クラウドにログイン済み（{id}）· ログアウト"),
    ("cloud_signout_confirm", "もう一度タップでログアウト"),
    ("signed_out", "クラウドからログアウトしました"),
    ("h_cloud", "外出先ログイン"),
    ("cloud_id", "外出先操作のアカウント ID"),
    ("cloud_pw", "外出先操作のパスワード"),
    ("verifying", "クラウドに確認中…"),
    ("cloud_done", "クラウドにログインしました"),
    ("setup_failed", "ログインに失敗しました: {err}"),
    ("scanning", "ネットワークを検索中…"),
    ("found_n", "{n} 台見つかりました"),
    ("found_none", "見つかりません。同じネットワークにあるか確認するか、IP を入力してください"),
    ("connecting", "接続中…"),
    ("cannot_reach", "{host} に接続できません: {err}"),
    ("add_failed", "{host} に接続できません。IP を確認してください"),
    ("set_failed", "設定できませんでした: {err}"),
    ("pin_title", "ピン留め：パネルを開いたまま固定"),
    ("pinned_on", "ピン留めしました"),
    ("pinned_off", "ピン留めを解除しました"),
    ("remove_title", "このエアコンを削除"),
    ("tray_quit", "終了"),
    ("e_bad_host", "IP アドレスの形式が正しくありません"),
    ("e_timeout", "タイムアウト"),
    ("e_unreachable", "接続できません"),
    ("e_bad_response", "応答を読み取れません"),
    ("e_no_cloud", "クラウド未設定"),
    ("e_bad_account", "アカウントまたはパスワードが違います"),
    ("e_no_password", "保存したパスワードが見つかりません。もう一度ログインしてください"),
    ("e_bad_path", "リクエストは / で始めてください"),
    ("e_device", "エアコンの応答「{ret}」"),
    ("e_cloud_failed", "ローカル接続不可、クラウドも失敗（{err}）"),
    ("e_keyring", "システムのキーチェーンを利用できません（{err}）"),
    ("e_unknown", "不明なエラー"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_every_key() {
        for lang in [Lang::ZhTw, Lang::Ja] {
            for (key, _) in EN {
                assert!(lang.table().iter().any(|(k, _)| k == key), "{lang:?} misses {key}");
            }
            assert_eq!(lang.table().len(), EN.len(), "{lang:?} has extra keys");
        }
    }

    #[test]
    fn formats_errors() {
        assert_eq!(Lang::En.error("cloud_failed:device:ACCOUNT NG"), "local network unreachable, and cloud failed (the unit answered “ACCOUNT NG”)");
        assert_eq!(Lang::ZhTw.error("timeout"), "連線逾時");
        assert_eq!(Lang::En.error("something odd"), "something odd");
    }
}

//! Writes names the way they are spelled, whatever pieces the recognizer heard them in:
//! `C P U` becomes `CPU`, `git hub` becomes `GitHub`.
//!
//! Only an exact match (ignoring spaces, case and punctuation) is rewritten, so this can fix the
//! spelling of a name but never guess one. Guesses are offered by [`crate::revise`] instead.
//!
//! Model numbers follow a pattern instead of a list: `A 1502` becomes `A1502`, see [`model`].

use std::collections::HashMap;
use std::sync::OnceLock;

const LIST: &str = include_str!("../../../data/tech_names.txt");
/// Longest name in recognized words; a spelled-out abbreviation counts one word per letter.
const MAX_WORDS: usize = 8;
/// After one of these a number counts or dates something: `选 A 2 个`, `方案 B 2026 年`.
const UNITS: &[&str] = &[
    "个", "天", "周", "年", "月", "日", "号", "点", "小时", "分钟", "秒", "元", "块", "人", "种",
    "条", "台", "件", "份", "张", "页", "倍", "岁", "米", "度", "名", "位", "十", "百", "千", "万",
    "亿",
];

/// Built-in names by their squeezed form.
fn builtin() -> &'static HashMap<String, &'static str> {
    static NAMES: OnceLock<HashMap<String, &'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let mut names = HashMap::new();
        for line in LIST
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let name = line.split('\t').next().unwrap_or_default();
            for form in line.split('\t') {
                names.insert(squeeze(form), name);
            }
        }
        names
    })
}

fn squeeze(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// `terms` is the user's own list and wins over the built-in one. Only its entries with a capital
/// letter say something about spelling; the others are left to the recognizer.
pub fn write(text: &str, terms: &[String]) -> String {
    let own: HashMap<String, &str> = terms
        .iter()
        .filter(|t| t.is_ascii() && t.contains(|c: char| c.is_ascii_uppercase()))
        .map(|t| (squeeze(t), t.as_str()))
        .filter(|(plain, _)| plain.len() >= 2)
        .collect();
    let find = |words: &[&str]| {
        let heard = words.concat();
        let plain = squeeze(&heard);
        let name = own
            .get(&plain)
            .copied()
            .or_else(|| builtin().get(&plain).copied())?;
        // "led" is not LED: an abbreviation is heard in capitals or letter by letter
        let abbreviation = !name.contains(|c: char| c.is_lowercase());
        let spelled = words.len() > 1 && words.iter().all(|w| w.len() == 1);
        (!abbreviation || spelled || !heard.contains(|c: char| c.is_ascii_lowercase()))
            .then_some(name)
    };

    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find(|c: char| c.is_ascii_alphanumeric()) {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.find(|c| !in_run(c)).unwrap_or(rest.len());
        // a full stop or a space after the last word belongs to the sentence
        let end = rest[..end].trim_end_matches(|c: char| !in_word(c)).len();
        let (run, after) = rest.split_at(end);
        rewrite(run, after, &find, &mut out);
        rest = after;
    }
    out.push_str(rest);
    out
}

fn in_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || "'+#_&".contains(c)
}

fn in_run(c: char) -> bool {
    in_word(c) || " -./".contains(c)
}

/// Whether `words[at]` and the number behind it are one model number: `A 1502`, `M 4 Pro`.
/// Only a single capital counts. Longer names are normally written apart (`RX 7900`, `iPhone 16`)
/// and the exceptions (`MP4`) are in the lists. When in doubt the space stays.
fn model(words: &[&str], at: usize, after: &str) -> bool {
    let digits = |w: &str| !w.is_empty() && w.bytes().all(|b| b.is_ascii_digit());
    let Some(number) = words.get(at + 1) else {
        return false;
    };
    // `plan B 2` and the options `A B C 3`; a full stop starts afresh.
    let continues = at > 0 && words[at - 1].ends_with(in_word);
    if words[at] == "I" || continues || !digits(number.trim_end_matches('.')) {
        return false;
    }
    match words.get(at + 2) {
        _ if number.ends_with('.') => true,
        // `A 3 year old`, `A 10 20 30`, `A 3 - 5`
        Some(next) => {
            next.starts_with(|c: char| c.is_ascii_alphanumeric())
                && !digits(next.trim_end_matches('.'))
                && !(words[at] == "A" && next.starts_with(|c: char| c.is_ascii_alphabetic()))
        }
        None => {
            let part = after.starts_with([',', ':'])
                && after[1..].starts_with(|c: char| c.is_ascii_digit());
            let after = after.trim_start();
            !part
                && !after.starts_with(['%', '％', '-', '/'])
                && !UNITS.iter().any(|unit| after.starts_with(unit))
        }
    }
}

fn rewrite<'a>(
    run: &str,
    after: &str,
    find: &impl Fn(&[&str]) -> Option<&'a str>,
    out: &mut String,
) {
    let words: Vec<&str> = run.split(' ').collect();
    let known = |at: usize| {
        (1..=MAX_WORDS.min(words.len() - at))
            .rev()
            .find_map(|n| find(&words[at..at + n]).map(|name| (n, name)))
    };
    let letter = |at: usize| words[at].len() == 1 && words[at].as_bytes()[0].is_ascii_uppercase();
    let mut at = 0;
    while at < words.len() {
        if at > 0 {
            out.push(' ');
        }
        let end = (at..words.len())
            .find(|&i| !letter(i))
            .unwrap_or(words.len())
            .max(at + 1);
        // Letters that are names from first to last: "C P U G P U", or "V S Code".
        let mut names = Vec::new();
        let mut next = at;
        while next < end {
            let Some((n, name)) = known(next) else { break };
            names.push(name);
            next += n;
        }
        if next >= end {
            out.push_str(&names.join(" "));
            at = next;
            continue;
        }
        if end == at + 1 && letter(at) && model(&words, at, after) {
            out.push_str(words[at]);
            out.push_str(words[at + 1]);
            at += 2;
            continue;
        }
        // Other single capitals are still most likely one abbreviation, unless they count up
        // like the options "A B C".
        let counting = words[at..end]
            .windows(2)
            .all(|w| w[0].as_bytes()[0] + 1 == w[1].as_bytes()[0]);
        out.push_str(&words[at..end].join(if counting { " " } else { "" }));
        at = end;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> String {
        write(text, &[])
    }

    #[test]
    fn writes_known_names_the_usual_way() {
        for (heard, expected) in [
            ("我在说 C P U 的时候", "我在说 CPU 的时候"),
            ("C P U G P U 都很热。", "CPU GPU 都很热。"),
            ("用 git hub 和 py torch", "用 GitHub 和 PyTorch"),
            ("GITHUB actions 挂了", "GitHub Actions 挂了"),
            ("open ai 的 chat gpt", "OpenAI 的 ChatGPT"),
            ("node js, vs code.", "Node.js, VS Code."),
            ("i phone 和 mac book pro", "iPhone 和 MacBook Pro"),
            ("P C I E 接口", "PCIe 接口"),
            ("启用 v a d，再导出 g g u f", "启用 VAD，再导出 GGUF"),
            ("检查 A B I F F I 和 L S P R P C", "检查 ABI FFI 和 LSP RPC"),
            ("配置 v l a n 和 c i d r", "配置 VLAN 和 CIDR"),
            ("y y d s，x s w l！", "YYDS，XSWL！"),
        ] {
            assert_eq!(plain(heard), expected);
        }
    }

    #[test]
    fn joins_unknown_abbreviations_but_not_options() {
        assert_eq!(plain("这个 S W E P 项目"), "这个 SWEP 项目");
        assert_eq!(plain("S C R I P T 文件"), "SCRIPT 文件"); // not "SCR IP T"
        assert_eq!(plain("选 A B C 都行"), "选 A B C 都行");
        assert_eq!(plain("X Y Z 三个轴"), "X Y Z 三个轴");
        assert_eq!(plain("plan B 不行"), "plan B 不行");
    }

    #[test]
    fn joins_a_letter_and_its_model_number() {
        let spoken = |text: &str| plain(&crate::clean::candidate(text));
        assert_eq!(
            spoken("比如 A 幺五零二，我听说它没有什么过于呃，我是说它没有私有协议"),
            "比如 A1502，我听说它没有什么过于，我是说它没有私有协议"
        );
        for (heard, expected) in [
            ("A 幺五零二", "A1502"),
            ("A幺五零二", "A1502"),
            ("比如A 幺五零二这款", "比如A1502这款"),
            ("比如A幺五零二这款", "比如A1502这款"),
            ("型号是 A 1502。", "型号是 A1502。"),
            ("A 1502. 然后", "A1502. 然后"),
            ("A 1502 多少钱", "A1502 多少钱"),
            ("坐 G 幺五零二次列车", "坐 G1502次列车"),
            ("主板 B 550，显卡 R X 7900", "主板 B550，显卡 RX 7900"),
            ("芯片是 M 4 Pro 和 M 3", "芯片是 M4 Pro 和 M3"),
            ("打印 A 4 纸", "打印 A4 纸"),
            ("放 M P 4 和 M P 3", "放 MP4 和 MP3"),
        ] {
            assert_eq!(spoken(heard), expected);
        }
        assert_eq!(
            write("用 A 1502 和 H 100", &["A 1502".to_owned()]),
            "用 A 1502 和 H100"
        );
    }

    #[test]
    fn keeps_other_numbers_apart() {
        for text in [
            "用 iPhone 16 和 Windows 11",
            "Python 3、Android 15 和 GPT 3",
            "显卡 RX 7900 和 RTX 4090",
            "in 2026, see page 3",
            "it is 100 and 2 at level 2",
            "A 3 year old and a 5 year old",
            "I 100 percent agree",
            "I 18 岁",
            "选 plan B 2 次",
            "选 A B C 3 个",
            "选 A 2 个，方案 B 2026 年上线",
            "方案 A 3 小时，方案 B 100 万",
            "温度 T 3.5，差值 T -5",
            "占比 A 50%，时间 B 12:30，金额 C 3,000",
            "范围 A 3-5、B 3 - 5 和 C 10 20 30",
            "x 3 和 B 5G",
        ] {
            assert_eq!(plain(text), text);
        }
    }

    #[test]
    fn leaves_ordinary_text_alone() {
        for text in [
            "",
            "今天天气不错。",
            "he led the raid, I think.",
            "I'm not sure, it's a rag",
            "用 C++ 和 C# 写",
            "3.14 和 10-20",
            "安卓原生的 material science",
            "go home and read a word",
            "Abi wrote a script for the server.",
            " 前后有空格 a ",
        ] {
            assert_eq!(plain(text), text);
        }
    }

    #[test]
    fn personal_spelling_wins() {
        let terms = [
            "Github".to_owned(),
            "Foo Bar".to_owned(),
            "herdr".to_owned(),
            "Gguf".to_owned(),
        ];
        assert_eq!(
            write("git hub foobar HERDR G G U F", &terms),
            "Github Foo Bar HERDR Gguf"
        );
    }

    #[test]
    fn the_list_is_clean() {
        let lines = || {
            LIST.lines()
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
        };
        let forms: Vec<_> = lines().flat_map(|l| l.split('\t')).map(squeeze).collect();
        assert!(
            forms.iter().all(|f| f.len() >= 2),
            "a name needs two letters"
        );
        assert_eq!(
            forms.len(),
            builtin().len(),
            "the same name is listed twice"
        );
        assert!(lines().all(|l| l.trim() == l && l.split(' ').count() <= MAX_WORDS));
    }
}

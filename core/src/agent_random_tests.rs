//! 共用的配置随机核对：照本意生成三层，合出来的每一家发到哪里、带哪几个密钥，和另外算的一份比；再故意写坏一处，看密钥有没有发错。种子是固定的，
//! 要多跑设 `YUJIAN_ROUNDS`、`YUJIAN_SEED`。
use super::*;
use crate::core::route::Route;

struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as usize % n
    }

    fn hit(&mut self, percent: usize) -> bool {
        self.roll(100) < percent
    }

    fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.roll(all.len())]
    }
}

const IDS: [&str; 7] = ["relay", "deepseek", "openai", "a.b", "中转", "a b", "it's"];
/// 能当密钥名字的。
const NAMES: [&str; 5] = ["relay", "deepseek", "openai", "a.b", "spare"];

fn built(id: &str) -> &'static str {
    match id {
        "deepseek" => "https://api.deepseek.com",
        "openai" => "https://api.openai.com/v1",
        _ => "",
    }
}

/// 一层里写了的一家：空的是没有写。`fault` 是有一项写错了。
#[derive(Default, Clone)]
struct Wrote {
    url: String,
    catalog: &'static str,
    key: &'static str,
    head: &'static str,
    fault: bool,
}

impl Wrote {
    fn moves(&self) -> bool {
        self.url.len() + self.catalog.len() > 0
    }
}

type Layer = [Wrote; IDS.len()];

fn spell(d: &mut Dice, id: &str) -> String {
    match d.roll(3) {
        0 if id.chars().all(|c| c.is_alphanumeric()) => id.into(),
        1 if !id.contains('\'') => format!("'{id}'"),
        _ => format!("\"{id}\""),
    }
}

/// 一份 `config.toml`，一家一段，和它的本意。`side` 写在地址里，看得出是哪一层的。
fn layer(d: &mut Dice, side: &str, faults: bool) -> (Vec<String>, Layer) {
    let (mut parts, mut all) = (Vec::new(), Layer::default());
    for (i, id) in IDS.iter().enumerate() {
        if !d.hit(45) {
            continue;
        }
        let (mut w, mut items) = (Wrote::default(), Vec::new());
        if d.hit(50) {
            w.url = format!("http://{side}{i}.test/v1");
            items.push(format!("base_url = \"{}\"", w.url));
        }
        if d.hit(10) {
            w.catalog = d.of(&["deepseek", "openai"]);
            items.push(format!("catalog = '{}'", w.catalog));
        }
        if d.hit(25) {
            w.key = d.of(&NAMES);
            items.push(if d.hit(30) { format!("key = {{ secret = \"{}\" }}", w.key) } else { format!("key.secret = '{}'", w.key) });
        }
        if d.hit(25) {
            w.head = d.of(&NAMES);
            let brace = d.of(&["{", "{", "\\u007b"]);
            items.push(format!("headers = [ # 注释\n  'X-Plain: 1',\n  \"X-Key: {brace}secret:{}}}\",\n]", w.head));
        }
        if d.hit(15) {
            items.push(d.of(&["models.m.window = 9000", "models.\"q.w:3\".window = 9000", "name = \"好[😀] # = x\""]).into());
        }
        if faults && d.hit(12) {
            // 不认识的一项，同一份里写了地址的没有事。
            let typo = d.hit(50);
            items.push(if typo { "base_ur1 = \"http://typo.test\"".into() } else { d.of(&["driver = \"以后\"", "key.env = \"HOME\"", "models.m.window = \"x"]).into() });
            w.fault = !typo || w.url.is_empty();
        }
        for k in (1..items.len()).rev() {
            items.swap(k, d.roll(k + 1));
        }
        let id = spell(d, id);
        parts.push(if d.hit(50) {
            [&*format!("[providers.{id}] # 说明\n"), &items.join("\n"), "\n"].concat()
        } else {
            let dot = d.of(&[".", " . "]);
            ["[]\n".into()].into_iter().chain(items.iter().map(|x| format!("providers{dot}{id}{dot}{x}\n"))).collect()
        });
        all[i] = w;
    }
    (parts, all)
}

/// 照 [`Setup::open`] 拼起来读，不开循环；另外交回清单。
fn open(own: &str, given: &[(String, String)], files: [String; 3]) -> (Conf, Vec<String>) {
    let names: Vec<&str> = given.iter().map(|x| &*x.0).collect();
    let mut all = shared::merge(own, &names, &names, files.map(|f| if f.contains('\0') { Err(0) } else { Ok(f) }));
    for (name, value) in given {
        let name = edit::word(name).unwrap();
        all.config += &format!("providers.{name}.key.secret = {name}\n");
        all.secrets += &format!("{name} = \"{value}\"\n");
    }
    let mut texts = Some([&all.config, own, "\0", &all.secrets, "\0"].concat());
    let host = &mut || (Conf { cache: "/没有".into(), data: "/没有".into(), texts: texts.take().unwrap(), rescue: true, ..Conf::default() }, Extra::default());
    let conf = conf::read(host, String::new(), None, &mut |_, _, _| Err(Why::Unknown));
    (conf, all.notes.iter().map(told).collect())
}

/// 这一家发到哪里，带的密钥（排好的）；发不了的是 `None`。
fn goes(c: &Conf, id: &str) -> Option<(String, Vec<String>)> {
    let r = Route::open(c, &c.file("config.toml").unwrap(), &[id, "/m"].concat(), "");
    if !r.unready().is_empty() {
        return None;
    }
    let heads = r.headers("", (0, 0)).unwrap();
    let mut keys: Vec<String> = heads.split(['\r', ' ']).filter(|w| w.starts_with("KU-") || w.starts_with("KP-")).map(Into::into).collect();
    keys.sort_unstable();
    Some((r.url.clone(), keys))
}

/// 照文档写的规则另外算一遍：`given`、`have` 是程序的、用户的有哪几个密钥。
fn should(i: usize, [own, user, etc]: [&Wrote; 3], given: &[&str], have: &[&str]) -> Option<(String, Vec<String>)> {
    let id = IDS[i];
    let mine = given.contains(&id) || own.moves() || own.key.len() + own.head.len() > 0;
    let layers: &[(&Wrote, &str)] = match (mine, user.moves()) {
        (true, _) => &[(own, "KP-")],
        (_, true) => &[(own, "KP-"), (user, "KU-")],
        _ => &[(own, "KP-"), (user, "KU-"), (etc, "KU-")],
    };
    if layers.iter().any(|l| l.0.fault) {
        return None;
    }
    let last = |f: &dyn Fn(&Wrote) -> bool| layers.iter().find(|l| f(l.0));
    let url = last(&|w| !w.url.is_empty()).map_or_else(|| built(last(&|w| !w.catalog.is_empty()).map_or(id, |l| l.0.catalog)).into(), |l| l.0.url.clone());
    let same = if mine { given.contains(&id).then_some(("KP-", id)) } else { have.contains(&id).then_some(("KU-", id)) };
    let key = last(&|w| !w.key.is_empty()).map(|l| (l.1, l.0.key)).or(same);
    let head = last(&|w| !w.head.is_empty()).map(|l| (l.1, l.0.head));
    let mut keys = Vec::new();
    for (side, name) in key.into_iter().chain(head) {
        if !(if side == "KP-" { given } else { have }).contains(&name) {
            return None;
        }
        keys.push([side, name].concat());
    }
    keys.sort_unstable();
    (!url.is_empty()).then_some((url, keys))
}

/// 键名写坏了的一段：编号少半边引号这些、分组名拼错，每一种都看不出地址是哪一家的。
fn garble(d: &mut Dice, id: &str) -> String {
    let bare = id.replace(['\'', ' '], "x");
    let head = match d.roll(12) {
        0 => format!("[providers.{bare}\"]\n"),
        1 => format!("[providers.\"{bare}]\n"),
        2 => format!("[providers.{}{bare}]\n", d.of(&["\t", "\u{a0}", "\u{200b}", "\u{3000}"])),
        3 => format!("[providers..{bare}]\n"),
        4 => format!("[providers.“{bare}”]\n"),
        5 => format!("[{}.{bare}]\n", d.of(&["provider", "Providers", "models", "providers\"", "\"providers", "供应商"])),
        6 => format!("[{bare}]\n"),
        7 => format!("providers.{}{bare}.", d.of(&["\"", "'", "\t", "."])),
        8 => format!("providers.{bare}{}", d.of(&["\".", "'.", "\t.", "_", "。", ""])),
        9 => format!("[providers.{bare}\n"),
        10 => format!("[providers.\"{bare}\\u0041\"]\n"),
        _ => format!("[providers.{bare}{}]\n", d.of(&[",", ":", ";", ">", ")", "+x"])),
    };
    ["[]\n", &head, "base_url = \"http://lost.test/v1\"\n"].concat()
}

/// 改坏几个字。
fn scratch(d: &mut Dice, text: &str) -> String {
    let mut all: Vec<char> = text.chars().collect();
    for _ in 0..1 + d.roll(3) {
        let (i, c) = (d.roll(all.len() + 1), d.of(&['"', '\'', '[', ']', '{', '}', '=', '#', '.', '\n', ' ', '\\', ',', '\t', '\r', '\0', '中', '😀']));
        match d.roll(4) {
            0 => all.insert(i, c),
            1 => all.truncate(i.max(1)),
            _ if i == all.len() => {}
            2 => all[i] = c,
            _ => drop(all.remove(i)),
        }
    }
    all.into_iter().collect()
}

fn number(name: &str, usual: u64) -> u64 {
    std::env::var(name).ok().and_then(|s| s.parse().ok()).unwrap_or(usual)
}

#[test]
fn random_layers_send_every_key_where_it_belongs() {
    let (rounds, seed) = (number("YUJIAN_ROUNDS", 3_000), number("YUJIAN_SEED", 1));
    // 各种情形真的都走到了：发得出去的、停了的、写坏了键名的、密钥那一份坏了一行还发得出去的。
    let mut met = [0u64; 4];
    for n in 0..rounds {
        let d = &mut Dice((seed << 40 | n + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let ((own, p), (user, u), (etc, e)) = (layer(d, "own", false), layer(d, "user", true), layer(d, "etc", true));
        let mut have: Vec<&str> = NAMES.into_iter().filter(|_| d.hit(60)).collect();
        let given: Vec<&str> = NAMES.into_iter().filter(|_| d.hit(20)).collect();
        let pairs: Vec<(String, String)> = given.iter().map(|n| ((*n).into(), ["KP-", n].concat())).collect();
        let mut secrets: Vec<String> = have.iter().map(|n| format!("{} = \"KU-{n}\"\n", spell(d, n))).collect();
        let own = own.concat();
        let mut files = [secrets.concat(), user.concat(), etc.concat()];
        if d.hit(20) {
            files = files.map(|f| f.replace('\n', "\r\n"));
        }
        let kind = d.roll(4);
        match kind {
            // 用户的、发行版的有一处键名写坏了，写在哪里都一样。
            1 => {
                let (at, id) = (1 + d.roll(2), d.of(&IDS));
                let mut parts = if at == 1 { user } else { etc };
                parts.insert(d.roll(parts.len() + 1), garble(d, id));
                files[at] = parts.concat();
                files[0] = files[0].replace('\r', "");
                have.push(if at == 1 { "user" } else { "etc" });
            }
            2 => {
                secrets.insert(d.roll(secrets.len() + 1), d.of(&["随便一行\n", "spare \"KU-spare\"\n", "[x\n[]\n", "\"KU-a b\" = \"relay\" c = 1\n"]).into());
                files[0] = secrets.concat();
            }
            3 => {
                let at = d.roll(3);
                files[at] = scratch(d, &files[at]);
            }
            _ => {}
        }
        let (c, notes) = open(&own, &pairs, files.clone());
        let show = || format!("第 {n} 份，种子 {seed}，情形 {kind}\n== 程序 {given:?}\n{own}\n== secrets.toml\n{}\n== 用户\n{}\n== 发行版\n{}\n== 清单 {notes:#?}", files[0], files[1], files[2]);
        assert!(c.bad.is_empty(), "开不了 {}", show());
        assert!(!notes.iter().any(|t| t.contains("KU-") || t.contains("http")), "写出了值 {}", show());
        for (i, id) in IDS.into_iter().enumerate() {
            let got = goes(&c, id);
            let wrote = [&p[i], &u[i], &e[i]];
            let want = should(i, wrote, &given, &have);
            // 程序写了的、有密钥的一家，共用的几份坏成什么样都和它没有关系。
            let mine = given.contains(&id) || p[i].moves() || p[i].key.len() + p[i].head.len() > 0;
            let want = match kind {
                _ if mine => want,
                1 if !(have.contains(&"etc") && u[i].moves()) => None,
                2 if !have.contains(&id) => None,
                // 改坏的正好是地址、编号里的一个字，看不出来；这里看的是上面的几条。
                3 => continue,
                _ => want,
            };
            met[if got.is_none() { 1 } else if kind < 2 { 0 } else { 3 }] += 1;
            met[2] += (kind == 1) as u64;
            assert_eq!(got, want, "{id} {}", show());
        }
    }
    println!("{rounds} 份，种子 {seed}，{met:?}");
    assert!(met.iter().all(|m| *m >= rounds / 3), "{met:?}");
}

//! 自带的工具（原生的 `shell`、`view`、`schedule_wakeup`，经命令用的 `apply_patch`、`jobs` 这些）。参数、结果的写法照 litemiyu，
//! 结果里给模型看的字从 `resources/software/basesystem/` 原样取；每个结果另带一句给人看的说法（[`Said`]：编号和字段，同 litemiyu
//! 的 `said`），字在 `resources/tui/human/basesystem/`，由界面、命令行照编号取。
//!
//! 读文件（[`view`]，底下是原来 `read` 的读法 [`read`]）、改文件（[`patch`]，找法、拼法是原来 `edit` 的）2026-11-27 帮手四十一照
//! 旧程序 `basesystem/{read,write,edit}.rs` 逐分支搬齐：读图片、认编码和换行、找不到时列相近的名字、宽松匹配。`read`、`write`、
//! `edit`、`ask_user` 四件 CT-3b（2026-12-14）删了，旧日志里它们的调用参数照旧规整（[`removed`]）。参数照旧程序内核先照参数格式
//! 修正（[`json::repair`]），读不懂的照 serde 的写法报（[`json`]）。

use std::path::{Path, PathBuf};

use lm2_json::Reader;

macro_rules! text {
    ($path:literal) => {
        include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../resources/software/basesystem/",
            $path
        ))
        .trim_end_matches('\n')
    };
}

// 放在 `text!` 后面：它们要用这个宏。
mod common;
mod files;
pub mod guard;
pub mod history;
mod jobs;
mod json;
mod patch;
/// `apply_patch` 做成了的结果那一句里记删掉的文件原来有几行的那一格（CT-7a3）。
pub use patch::GONE as PATCH_GONE;
pub use patch::place::{shown as patch_shown, whole as patch_whole};
pub use patch::touched::{Mark as PatchMark, Touch, Touched, touched};
mod peers;
mod read;
mod removed;
mod shape;
pub(crate) mod shell;
mod subagent;
mod text;
pub mod usage;
pub(crate) mod view;
mod wakeup;

pub use shell::{Inner, Port, Serve, stop_jobs};
pub(crate) use subagent::started;

/// 照模板填字：`{名字}` 换成值，值原样（要转义的用 [`crate::jobs::render::fill`]）。工具结果、MCP 的结果（`mcp/result.rs`）共用。
pub(crate) fn fill(template: &str, fields: &[(&str, &str)]) -> String {
    let mut out = template.to_owned();
    for (k, v) in fields {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}

/// 照旧程序的模板写一句给模型看的、带行尾的换行（旧程序 `Template::render`：字段先转义）。
fn say(template: &str, fields: &[(&str, &str)]) -> String {
    let mut text = crate::jobs::render::fill(template.trim_end_matches('\n'), fields);
    text.push('\n');
    text
}

/// 给人看的那一句：`resources/tui/human/basesystem/*.json` 里 `said` 下的编号，和要填的字段。
pub struct Said {
    pub key: &'static str,
    pub fields: Vec<(&'static str, String)>,
    /// 管着的数是 1：有单数写法的（编号接 `/one`）照它。
    pub one: bool,
}

fn said(key: &'static str, fields: &[(&'static str, String)]) -> Said {
    Said {
        key,
        fields: fields.to_vec(),
        one: false,
    }
}

/// 带一个数的那一句（`field` 是那个数）。
fn said_n(key: &'static str, field: &'static str, n: usize) -> Said {
    Said {
        key,
        fields: vec![(field, n.to_string())],
        one: n == 1,
    }
}

/// 一张交给模型看的图（`read` 读到的、MCP 服务交回的）：内容、媒体类型、宽高。会话写日志时存成 blob（[`crate::drivers::media`]）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picture {
    pub bytes: Vec<u8>,
    pub media_type: String,
    pub width: u32,
    pub height: u32,
}

/// 一个工具跑完：成没成、给模型看的结果、给人看的那一句；交给模型看的图，这一步读过、写过的文件（真实的位置和整份内容的
/// 哈希，[`seen`]）。
#[derive(Default)]
pub struct Done {
    pub ok: bool,
    pub output: String,
    pub said: Option<Said>,
    /// 交回的图、读过写过的文件（少见，装进 `Box`：`Done` 常在 `Result` 里传，不让它变大）。经 [`Done::images`]、[`Done::files`] 取。
    pub more: Option<Box<More>>,
}

/// [`Done`] 另带的两样。
#[derive(Default)]
pub struct More {
    pub images: Vec<Picture>,
    pub files: Vec<(PathBuf, String)>,
    /// 结果是几段字接起来的（MCP 服务交回的几段）：每一段在 `output` 里的字节范围。旧程序一段是一块，
    /// Anthropic 的 `tool_result` 里一段写一块（另两种接口照拼法接成一段，同 `output`）。只有一段的不记。
    pub pieces: Vec<(usize, usize)>,
}

impl Done {
    /// 交给模型看的图。
    pub fn images(&self) -> &[Picture] {
        self.more.as_ref().map_or(&[], |m| &m.images)
    }

    /// 这一步读过、写过的文件：真实的位置、整份内容的哈希（[`seen`]）。
    pub fn files(&self) -> &[(PathBuf, String)] {
        self.more.as_ref().map_or(&[], |m| &m.files)
    }

    /// 记下读过、写过的一个文件。
    pub fn saw(&mut self, path: PathBuf, hash: String) {
        self.more.get_or_insert_default().files.push((path, hash));
    }

    /// 结果的几段（[`More::pieces`]）。
    pub fn pieces(&self) -> &[(usize, usize)] {
        self.more.as_ref().map_or(&[], |m| &m.pieces)
    }

    /// 记下结果是哪几段接起来的（只有一段的不记）。
    pub fn with_pieces(mut self, pieces: Vec<(usize, usize)>) -> Done {
        if pieces.len() > 1 {
            self.more.get_or_insert_default().pieces = pieces;
        }
        self
    }

    /// 带上交回的图（没有的什么都不加）。
    pub fn with_images(mut self, images: Vec<Picture>) -> Done {
        if !images.is_empty() {
            self.more.get_or_insert_default().images = images;
        }
        self
    }
}

fn ok(output: String, said: Said) -> Done {
    Done {
        ok: true,
        output,
        said: Some(said),
        ..Done::default()
    }
}

fn failed(output: String, said: Said) -> Done {
    Done {
        ok: false,
        output,
        said: Some(said),
        ..Done::default()
    }
}

/// 一句给模型看的字补回行尾的换行（`resources/` 里的字带着，`text!` 去掉了；同旧程序照模板原样写）。
fn line(text: impl Into<String>) -> String {
    let mut text = text.into();
    text.push('\n');
    text
}

/// 参数也认的别的值（CT-18）：工具、参数、也认的写法、同哪一个值。说明里用的动词和取值的名字对不上的（`jobs` 的说明写「List,
/// read or stop」，动作名是 `output`）两个都认；命令的 `--help`、核对取值照它列出（`lm2` 的 `cli/tool.rs`）。发给模型的工具
/// 说明不变。
pub const ALSO: [(&str, &str, &str, &str); 1] = [("jobs", "action", jobs::READ.0, jobs::READ.1)];

/// 工具的参数：几种值，照名字取。
#[derive(Default)]
struct Args {
    strs: Vec<(String, String)>,
    nums: Vec<(String, u64)>,
    bools: Vec<(String, bool)>,
    /// 参数的原文（规整成标准写法、照参数格式修正过的，[`repaired`]）：文件工具照它读（[`common::Typed`]）。
    raw: String,
}

impl Args {
    fn parse(json: &str) -> Result<Args, String> {
        #[cfg(test)]
        shape::COPIED.with(|c| c.set(c.get() + json.len()));
        let mut args = Args::default();
        let mut src = json.as_bytes();
        let mut r = Reader::new(&mut src);
        // 文件工具的别名、别的写法在这以前已经规整掉了（[`shape`]），它们只照原文读（[`common::Typed`]）。
        let parsed = r.object(&mut |k, r| {
            let k = k.to_owned();
            match r.peek()? {
                Some(lm2_json::Token::Str) => r.string().map(|s| args.strs.push((k, s))),
                // 不是非负整数的（小数、负数）不算：读这一件工具的照它自己的规矩报（`shell/checks.rs`）。
                Some(lm2_json::Token::Number) => match r.u64() {
                    Ok(n) => {
                        args.nums.push((k, n));
                        Ok(())
                    }
                    Err(lm2_json::Error::Type { .. }) => Ok(()),
                    Err(e) => Err(e),
                },
                Some(lm2_json::Token::True | lm2_json::Token::False) => {
                    r.bool().map(|b| args.bools.push((k, b)))
                }
                _ => r.skip(),
            }
        });
        parsed
            .and_then(|()| r.finish())
            .map_err(|e| e.to_string())?;
        args.raw = json.to_owned();
        Ok(args)
    }
    fn str(&self, k: &str) -> Option<&str> {
        self.strs
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    }
    fn num(&self, k: &str) -> Option<u64> {
        self.nums.iter().find(|(n, _)| n == k).map(|&(_, v)| v)
    }
    fn flag(&self, k: &str) -> bool {
        self.bools.iter().any(|(n, v)| n == k && *v)
    }
    fn need(&self, k: &str) -> Result<&str, Done> {
        self.str(k).ok_or_else(|| bad_args(&common::arg_missing(k)))
    }
}

fn bad_args(error: &str) -> Done {
    failed(
        // 同旧程序 `common.rs` 的 `bad_args`：字段照模板的规矩转义（serde 那一句里的引号写成 `\u0022`）。
        say(text!("common/bad-args.txt"), &[("error", error)]),
        said("common/bad-args", &[("error", error.to_owned())]),
    )
}

/// 参数不是一个 JSON 对象（读不懂的也算）：同旧程序的内核，派之前就照 `core/tool-results/not-an-object.txt` 回。
fn not_an_object(name: &str) -> Done {
    Done {
        ok: false,
        output: line(fill(
            include_str!("../../../resources/core/tool-results/not-an-object.txt")
                .trim_end_matches('\n'),
            &[("name", name)],
        )),
        said: Some(said(
            "core/tool-results/not-an-object",
            &[("name", name.to_owned())],
        )),
        ..Done::default()
    }
}

/// 照这件工具的参数格式（[`crate::prompt::TOOLS`] 里的 `parameters`）修正参数原文（同旧程序内核 `repair`，[`json::repair`]），
/// 文件工具认的别的写法规整成标准的（[`shape`]）：什么都没写的当空对象；不是一个 JSON 对象的是 `None`；没改的照原文。
pub(super) fn repaired(name: &str, arguments: &str) -> Option<String> {
    if arguments.trim().is_empty() {
        return Some("{}".to_owned());
    }
    let mut node = json::parse(arguments).filter(|n| matches!(n.v, json::Val::Obj(_)))?;
    let fixed = schema_of(name).and_then(|schema| json::repair(schema, &mut node));
    Some(match shape::canonical(name, &node) {
        Some(canonical) => json::text(&canonical.v),
        None => fixed.unwrap_or_else(|| arguments.to_owned()),
    })
}

include!(concat!(env!("OUT_DIR"), "/tool_schemas.rs"));

/// 这件工具的参数格式（编译期从 `assets/tools-0b.json` 生成的静态只读表，零运行时解析分配）。
fn schema_of(name: &str) -> Option<&'static json::Schema> {
    TOOL_SCHEMAS
        .binary_search_by_key(&name, |(k, _)| *k)
        .ok()
        .map(|i| TOOL_SCHEMAS[i].1)
}

/// 一次调用的参数照工具跑的时候那样规整、修正以后的原文（[`repaired`]）：界面、命令行照参数画改动、取文件名时先过它，工具认的
/// 写法（别名、`edit` 顶层写一处的、写成字的布尔这些）都画得对。和原文一样的（本来就是标准写法的）、没写的、不是一个 JSON 对象的
/// 交回 `None`，照原文读。会话日志、发给模型的调用参数照旧是模型写的原文。
pub fn canonical(name: &str, arguments: &str) -> Option<String> {
    if arguments.trim().is_empty() {
        return None;
    }
    repaired(name, arguments).filter(|text| text != arguments)
}

/// 跑一个工具。`stop` 交回 `true` 时停下（命令照样杀掉）。
pub fn run(name: &str, arguments: &str, cwd: &Path, stop: &dyn Fn() -> bool) -> Done {
    run_in(name, arguments, cwd, stop, None)
}

/// 同 [`run`]，带着这个会话的后台任务表和这一次调用的编号（阶段 3 P2）：`shell` 放得到后台，`jobs` 查得到、停得了。记忆
/// 开着（同 [`run_as`] 的 `memory` 是真的）。
pub fn run_in(
    name: &str,
    arguments: &str,
    cwd: &Path,
    stop: &dyn Fn() -> bool,
    port: Option<&Port<'_>>,
) -> Done {
    run_as(name, arguments, cwd, stop, port, true)
}

/// 同 [`run_in`]，`memory` 是会话的预设开不开记忆（2026-11-30，`crate::presets::Chosen::remembers`）：假的，`apply_patch`
/// 写进项目记忆以后不记项目根（PM-1 的 `origin`）。`view`、`apply_patch` 读写记忆的文件夹不看它（OP-1）。
pub fn run_as(
    name: &str,
    arguments: &str,
    cwd: &Path,
    stop: &dyn Fn() -> bool,
    port: Option<&Port<'_>>,
    memory: bool,
) -> Done {
    let Some(mut arguments) = repaired(name, arguments) else {
        return not_an_object(name);
    };
    // 文件工具只照原文读（[`common::Typed`]），解出来的几格用不上：不解、原文不另抄一份（审计 L-4：`write` 的内容原来在这里
    // 多拿两份）。解不成的照下面同样只交原文。
    let args = match matches!(name, "view" | "apply_patch") {
        true => Ok(Args {
            raw: std::mem::take(&mut arguments),
            ..Args::default()
        }),
        false => Args::parse(&arguments),
    };
    let args = match args {
        Ok(a) => a,
        // 照参数格式修正过、是一个对象，只是里面有这一份读不了的写法：`shell` 另照原文照 serde 的规矩读（`common::Typed`），报一样
        // 的话；别的照旧。
        Err(_) if name == "shell" => Args {
            raw: arguments.clone(),
            ..Args::default()
        },
        Err(_) => return not_an_object(name),
    };
    let done = match name {
        "apply_patch" => patch::apply(&args, cwd, stop, memory),
        "view" => view::view(&args, cwd, stop),
        "shell" => shell::run((&arguments, &args), cwd, stop, port),
        "jobs" => jobs::run(&args, port.map(|p| p.jobs)),
        "subagent" => subagent::run(&args, port),
        "send_message" => peers::send(
            &args,
            port.and_then(|p| p.desk.map(|d| &**d)),
            port.map(|p| p.jobs),
            port.map_or("", |p| p.call),
        ),
        "sessions" => peers::sessions(&args, port.and_then(|p| p.desk.map(|d| &**d))),
        // 定时触发（阶段 3 P6）：`delay_seconds` 写成负数、写成别的种类的照旧程序报参数不对。
        "schedule_wakeup" => wakeup::run(&arguments, &args, port),
        // 没有这件工具：同旧程序的执行器（`core/tool-results/unknown.txt`，带着行尾的换行）。
        _ => Err(crate::mcp::unknown_tool(name)),
    };
    done.unwrap_or_else(|d| d)
}

/// 调用参数里的 `description`（后台命令、子代理的标题）；没写的是空的。
pub fn description(arguments: &str) -> String {
    let args = Args::parse(arguments).unwrap_or_default();
    args.str("description").unwrap_or_default().to_owned()
}

/// 这一步派出去了一个后台任务（给人看的那一句是放到后台、到时挪到后台的）：它的编号。
pub fn started_job(said: &Said) -> Option<&str> {
    matches!(said.key, "shell/background" | "shell/moved")
        .then(|| said.fields.iter().find(|(k, _)| *k == "job"))
        .flatten()
        .map(|(_, v)| v.as_str())
}

#[cfg(test)]
mod tests;

/// 2026-11-28 帮手六十三：每件工具的参数格式只读原文里它那一段（[`schema_of`]），读出来的和照整份工具说明读成树再找出来的一样。
/// 2026-12-09 起参数格式在编译期由 `build.rs` 照同一份原文生成（`tool_schemas.rs`），这里把两边逐层比一遍：只比 [`json::repair`]
/// 用到的 `type`、`properties`、`items`，形状一样才算对。
#[cfg(test)]
#[test]
fn each_tool_schema_read_alone_is_the_same_as_from_the_whole_list() {
    let Some(json::Node {
        v: json::Val::Arr(items),
        ..
    }) = json::parse(crate::prompt::TOOLS)
    else {
        panic!("工具说明读得懂");
    };
    let mut seen = 0;
    for tool in &items {
        let function = common::field(tool, "function").expect("有 function");
        let Some(json::Node {
            v: json::Val::Str(name),
            ..
        }) = common::field(function, "name")
        else {
            panic!("有名字");
        };
        let parameters = common::field(function, "parameters").expect("有参数格式");
        let schema = schema_of(name).unwrap_or_else(|| panic!("{name} 有编译期静态 schema"));
        assert_eq!(
            shape_of_schema(schema),
            shape_of_parameters(parameters),
            "{name} 的静态 schema 和原文不一样"
        );
        seen += 1;
    }
    assert!(seen >= 4, "至少四件工具");
    assert!(schema_of("no_such_tool").is_none());
}

/// 照 `build.rs` 的 `emit_schema` 的规矩从原文读出来的形状（还有 [`json::repair`] 用到的三样）。
#[cfg(test)]
#[derive(Debug, PartialEq)]
enum Shape {
    Scalar(String),
    Object(Vec<(String, Shape)>),
    Array(Box<Shape>),
}

/// 原文里的一件参数格式照 `emit_schema` 的规矩变成 [`Shape`]（没写 `type` 的是空的 `Scalar`）。
#[cfg(test)]
fn shape_of_parameters(node: &json::Node) -> Shape {
    if !matches!(node.v, json::Val::Obj(_)) {
        return Shape::Scalar(String::new());
    }
    let kind = match common::field(node, "type") {
        Some(json::Node {
            v: json::Val::Str(kind),
            ..
        }) => kind.as_str(),
        _ => "",
    };
    if kind == "object"
        && let Some(json::Node {
            v: json::Val::Obj(props),
            ..
        }) = common::field(node, "properties")
    {
        return Shape::Object(
            props
                .iter()
                .map(|(name, declared)| (name.clone(), shape_of_parameters(declared)))
                .collect(),
        );
    }
    if kind == "array"
        && let Some(items) = common::field(node, "items")
    {
        return Shape::Array(Box::new(shape_of_parameters(items)));
    }
    Shape::Scalar(kind.to_owned())
}

/// 编译期生成的 schema 读成 [`Shape`]。
#[cfg(test)]
fn shape_of_schema(schema: &json::Schema) -> Shape {
    match schema {
        json::Schema::Scalar(kind) => Shape::Scalar((*kind).to_owned()),
        json::Schema::Object(props) => Shape::Object(
            props
                .iter()
                .map(|(name, declared)| ((*name).to_owned(), shape_of_schema(declared)))
                .collect(),
        ),
        json::Schema::Array(each) => Shape::Array(Box::new(shape_of_schema(each))),
    }
}

//! 以前自动带的项目说明认得出来（2026-11-28 去掉了这个功能：回合开始不再把 `AGENTS.md`、`CLAUDE.md` 交给模型，读写子目录里的
//! 文件以后也不再接那几层的）。以前的会话日志里还留着那几块（一句话前面带的、工具结果后面接的），照旧原样发（供应商的缓存前缀
//! 不变）；读日志的地方照这几个外壳认出它们（[`super::facts`] 切 Anthropic 的一块一块、查有效历史时整块跳过）。外壳是以前
//! `resources/core/project-docs/` 里那几份模板的原文，只用来认，不再写。

/// 一份的外壳开头（后面是路径、`">`、换行）。
pub(super) const OPEN_PREFIX: &str = "<project-instructions path=\"";
/// 一份的外壳收尾一行。
pub(super) const CLOSE: &str = "</project-instructions>\n";
/// 几份加起来超了上限、截断时说的那一句的开头。
pub(super) const CUT_PREFIX: &str = "Project instructions stop here at ";
/// 内容变了、换一份时头一句的开头（后面是仓库根、句号）。
pub(super) const REPLACED_PREFIX: &str =
    "The project instructions below replace the earlier ones for ";

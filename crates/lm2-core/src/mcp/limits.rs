//! MCP 服务列出来的工具最多收多少（审计 L-6，2026-12-04）：原来只限页数，5000 件 10 kB 的工具常驻 119 MB、每次请求 31 MB，
//! 2 万件时程序被 500 MB 的上限杀掉。现在照服务给的先后收，过了下面三条上限的不收，并且在下一个回合开始时提示一句
//! （[`super::Servers::untold`]）。
//!
//! 常见的服务里工具最多的是 GitHub 的官方服务：全部打开约 100 件，交给模型的说明约 6 万 token（约 250 kB）。三条上限都给它
//! 留了十倍以上的余量；4 MiB 约合一百万 token，已经比现有模型的上下文都大，再多交给模型也用不上。

use super::json::J;

/// 一个服务最多收几件工具。
pub(crate) const MOST_TOOLS: usize = 1000;

/// 一件工具（服务给的原文：名字、说明、参数格式）最多几个字节，大的那一件不收。
pub(crate) const MOST_TOOL_BYTES: usize = 64 * 1024;

/// 所有服务的工具合起来最多几个字节：列一个服务时照它（服务给的原文），回合开始拼请求时几个服务合起来照它（交给模型的那一项）。
pub(crate) const MOST_ALL_BYTES: usize = 4 * 1024 * 1024;

/// 列一个服务时收着的工具。
#[derive(Default)]
pub(crate) struct Taken {
    pub tools: Vec<J>,
    /// 收了的一共几个字节（原文）。
    bytes: usize,
    /// 有没收的。
    pub cut: bool,
    scratch: Vec<u8>,
}

impl Taken {
    /// 照先后收一页；交回还要不要接着翻（件数、字节满了的不再翻，后面的都算没收）。
    #[optimize(size)]
    pub(crate) fn page(&mut self, page: Vec<J>) -> bool {
        for tool in page {
            if self.tools.len() >= MOST_TOOLS {
                self.cut = true;
                return false;
            }
            self.scratch.clear();
            tool.write(&mut self.scratch);
            let size = self.scratch.len();
            if size > MOST_TOOL_BYTES {
                self.cut = true;
                continue;
            }
            if self.bytes + size > MOST_ALL_BYTES {
                self.cut = true;
                return false;
            }
            self.bytes += size;
            self.tools.push(tool);
        }
        true
    }
}

/// 提示的那一句：服务名、三条上限。
#[optimize(size)]
pub(crate) fn said(server: &str) -> crate::tools::Said {
    crate::tools::Said {
        key: "core/mcp/tools-cut",
        fields: vec![
            ("server", server.to_owned()),
            ("tools", MOST_TOOLS.to_string()),
            ("kib", (MOST_TOOL_BYTES / 1024).to_string()),
            ("mib", (MOST_ALL_BYTES / 1024 / 1024).to_string()),
        ],
        one: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(i: usize, description: &str) -> J {
        J::parse(
            format!(
                r#"{{"name":"t{i}","description":"{description}","inputSchema":{{"type":"object"}}}}"#
            )
            .as_bytes(),
        )
        .unwrap()
    }

    #[test]
    fn many_tools_stop_at_the_count() {
        let mut taken = Taken::default();
        let page: Vec<J> = (0..MOST_TOOLS + 5).map(|i| tool(i, "说明😀")).collect();
        assert!(!taken.page(page), "满了不再翻");
        assert_eq!(taken.tools.len(), MOST_TOOLS);
        assert!(taken.cut);
    }

    #[test]
    fn a_huge_tool_is_skipped_and_the_rest_kept() {
        let mut taken = Taken::default();
        let huge = "说".repeat(MOST_TOOL_BYTES / 3 + 10);
        let page = vec![tool(0, "小😀"), tool(1, &huge), tool(2, "也小😀")];
        assert!(taken.page(page), "单件太大的跳过，接着翻");
        let names: Vec<&str> = taken.tools.iter().filter_map(|t| t.text("name")).collect();
        assert_eq!(names, ["t0", "t2"]);
        assert!(taken.cut);
    }

    #[test]
    fn the_bytes_stop_at_the_total() {
        // 审计的样子：每件说明 10 kB，翻很多页。
        let description = "说".repeat(10 * 1024 / 3);
        let mut taken = Taken::default();
        let mut pages = 0;
        while pages < 50
            && taken.page(
                (0..100)
                    .map(|i| tool(pages * 100 + i, &description))
                    .collect(),
            )
        {
            pages += 1;
        }
        assert!(taken.cut);
        assert!(taken.bytes <= MOST_ALL_BYTES);
        assert!(
            taken.tools.len() > 300 && taken.tools.len() < 420,
            "{}",
            taken.tools.len()
        );
        let fine: Vec<J> = (0..100).map(|i| tool(i, "普通的说明🙂")).collect();
        let mut normal = Taken::default();
        assert!(normal.page(fine));
        assert_eq!(normal.tools.len(), 100);
        assert!(!normal.cut, "平常的服务一件不少");
    }
}

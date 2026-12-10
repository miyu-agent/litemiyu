//! 一个系统属性存在哪个文件里（TZ-1，2026-12-07）：bionic 自己查的办法。属性按 SELinux 上下文分文件放在
//! `/dev/__properties__/<上下文>` 下，哪个名字归哪个上下文由 `/dev/__properties__/property_info` 说（Android 9 起，init 照
//! `property_contexts` 写成的前缀树，所有进程都读它；bionic 的 `system_properties/contexts_serialized.cpp` 的
//! `LoadDefaultPath`）。`persist.sys.timezone` 在各版本里待过的上下文不一样（AOSP `system/sepolicy` 的
//! `private/property_contexts`：7～11 归 `persist.sys.` 前缀的 `system_prop`，12、13 是 `exported_system_prop`，14 起是
//! `timezone_prop`），厂商还能改，所以先照这份查，查不出来再按候选的几个文件找（`super::system_zone`）。
//!
//! 格式（AOSP `system/core/property_service/libpropertyinfoparser`，`property_info_parser.h`、`.cpp`；整数都是本机字节序，
//! Android 上都是小端；所有偏移都从文件头算起）：
//! - 头：`current_version`、`minimum_supported_version`、`size`（整个文件的字节数）、`contexts_offset`、`types_offset`、
//!   `root_offset`，各 4 字节。bionic 只认 `minimum_supported_version` 不大于 1、`size` 等于文件长度的，这里照同样的规矩。
//! - 上下文表：`contexts_offset` 处是个数，后面是每个名字（以 0 结尾的字符串）的偏移。
//! - 前缀树的节点：本节点的条目、孩子数、孩子表、前缀数、前缀表、精确名数、精确名表（各 4 字节）；表里是一个个偏移。
//! - 条目：名字的偏移、名字长、上下文的序号、类型的序号（各 4 字节；序号是 `0xffffffff` 的是没有）。
//!
//! 查法照 `PropertyInfoArea::GetPropertyInfoIndexes`：按 `.` 一段一段往下走，经过的每个节点自己的上下文、节点上第一个对得上的
//! 前缀都会更新「到这里为止的上下文」；走到底以后先看精确名，再看前缀。这份文件是别人写的：每一处读都查界限，个数不许超过文件
//! 能放下的，名字有长度上限，上下文的名字只许是能放进路径的那几种字；坏了就当查不出来。

/// 头、节点、条目各多长。
const HEAD: usize = 24;
const NONE: u32 = u32::MAX;
/// 上下文名字（`u:object_r:…:s0`）最长多少字节：放得进一个文件名。
const CONTEXT_MAX: usize = 255;

/// 照 `property_info`（文件的全部字节）查名字是 `name` 的属性归哪个上下文。格式不对、查不出来的是 `None`。
pub(in crate::clock) fn context_of(info: &[u8], name: &str) -> Option<String> {
    let area = Area::new(info)?;
    let index = area.lookup(name)?;
    area.context(index)
}

struct Area<'a> {
    bytes: &'a [u8],
}

/// 树上的一个节点：条目和几张表的位置。
struct Node {
    entry: usize,
    children: (u32, usize),
    prefixes: (u32, usize),
    exact: (u32, usize),
}

/// 一个条目：名字的偏移、名字长、上下文的序号。
struct Entry {
    name: usize,
    len: usize,
    context: u32,
}

impl<'a> Area<'a> {
    fn new(bytes: &'a [u8]) -> Option<Self> {
        let area = Self { bytes };
        if area.int(4)? > 1 || usize::try_from(area.int(8)?).ok()? != bytes.len() {
            return None;
        }
        (bytes.len() >= HEAD).then_some(area)
    }

    fn int(&self, at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(
            self.bytes.get(at..at.checked_add(4)?)?.try_into().ok()?,
        ))
    }

    fn offset(&self, at: usize) -> Option<usize> {
        usize::try_from(self.int(at)?).ok()
    }

    /// 一张表：个数和起点。个数多到文件放不下的算坏。
    fn table(&self, count_at: usize, start_at: usize) -> Option<(u32, usize)> {
        let count = self.int(count_at)?;
        let start = self.offset(start_at)?;
        let need = usize::try_from(count).ok()?.checked_mul(4)?;
        (start.checked_add(need)? <= self.bytes.len()).then_some((count, start))
    }

    /// 表里第 `i` 个偏移。
    fn item(&self, table: (u32, usize), i: u32) -> Option<usize> {
        (i < table.0).then_some(())?;
        self.offset(
            table
                .1
                .checked_add(usize::try_from(i).ok()?.checked_mul(4)?)?,
        )
    }

    fn node(&self, at: usize) -> Option<Node> {
        Some(Node {
            entry: self.offset(at)?,
            children: self.table(at.checked_add(4)?, at.checked_add(8)?)?,
            prefixes: self.table(at.checked_add(12)?, at.checked_add(16)?)?,
            exact: self.table(at.checked_add(20)?, at.checked_add(24)?)?,
        })
    }

    fn entry(&self, at: usize) -> Option<Entry> {
        Some(Entry {
            name: self.offset(at)?,
            len: self.offset(at.checked_add(4)?)?,
            context: self.int(at.checked_add(8)?)?,
        })
    }

    /// `at` 处以 0 结尾的字符串（不含 0）。找不到结尾的算坏。
    fn text(&self, at: usize) -> Option<&'a [u8]> {
        let rest = self.bytes.get(at..)?;
        Some(&rest[..rest.iter().position(|&b| b == 0)?])
    }

    /// `GetPropertyInfoIndexes` 的上下文那一半。
    fn lookup(&self, name: &str) -> Option<u32> {
        let mut found = NONE;
        let mut node = self.node(self.offset(20)?)?;
        let mut rest = name.as_bytes();
        loop {
            let own = self.entry(node.entry)?.context;
            if own != NONE {
                found = own;
            }
            self.prefix(&node, rest, &mut found)?;
            let Some(dot) = rest.iter().position(|&b| b == b'.') else {
                break;
            };
            let Some(child) = self.child(&node, &rest[..dot])? else {
                break;
            };
            node = child;
            rest = &rest[dot + 1..];
        }
        for i in 0..node.exact.0 {
            let entry = self.entry(self.item(node.exact, i)?)?;
            if self.text(entry.name)? == rest {
                return Some(if entry.context == NONE {
                    found
                } else {
                    entry.context
                })
                .filter(|&c| c != NONE);
            }
        }
        self.prefix(&node, rest, &mut found)?;
        (found != NONE).then_some(found)
    }

    /// 名字正好是 `part` 的孩子。表坏了是 `None`，没有这个孩子是 `Some(None)`。
    fn child(&self, node: &Node, part: &[u8]) -> Option<Option<Node>> {
        for i in 0..node.children.0 {
            let at = self.item(node.children, i)?;
            let child = self.node(at)?;
            if self.text(self.entry(child.entry)?.name)? == part {
                return Some(Some(child));
            }
        }
        Some(None)
    }

    /// `CheckPrefixMatch`：节点上的前缀照先后（长的在前），第一个是 `rest` 开头的那个有上下文的话，更新 `found`。
    fn prefix(&self, node: &Node, rest: &[u8], found: &mut u32) -> Option<()> {
        for i in 0..node.prefixes.0 {
            let entry = self.entry(self.item(node.prefixes, i)?)?;
            if entry.len > rest.len() {
                continue;
            }
            let start = entry.name;
            let prefix = self.bytes.get(start..start.checked_add(entry.len)?)?;
            if rest.starts_with(prefix) {
                if entry.context != NONE {
                    *found = entry.context;
                }
                return Some(());
            }
        }
        Some(())
    }

    /// 第 `index` 个上下文的名字。只收能直接当文件名的（`u:object_r:exported_system_prop:s0` 这样）。
    fn context(&self, index: u32) -> Option<String> {
        let table = (
            self.int(self.offset(12)?)?,
            self.offset(12)?.checked_add(4)?,
        );
        let name = self.text(self.item(table, index)?)?;
        let ok = !name.is_empty()
            && name.len() <= CONTEXT_MAX
            && name
                .iter()
                .all(|&b| b.is_ascii_alphanumeric() || b"_:.-".contains(&b))
            && name != b"."
            && name != b"..";
        ok.then(|| String::from_utf8_lossy(name).into_owned())
    }
}

#[cfg(test)]
pub(in crate::clock) mod tests;

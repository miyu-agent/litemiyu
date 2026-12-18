//! 门面的加、改、删供应商：照设置页「供应商和模型」的编辑窗算。造同一个编辑窗（[`forms::vendor`]、[`forms::provider`]），把
//! 应用给的值填进窗里的那几行，交给同一个 [`apply::apply`] 算要改的几项、[`apply::secret`] 起密钥名，再照写线程的那一件写；删照
//! 「删除」那一下（[`apply::deletes`]）。

use crate::compat::config::Value;
use crate::compat::config::key::fill;
use crate::compat::config::secret::Reference;
use crate::compat::settings::Edit;
use crate::settings::models::apply;
use crate::settings::models::forms::{self, Field, Form, Val};
use crate::settings::models::pick::Delete;

use super::{Refused, Remote};

/// 要交给写线程的新 key：编号、预计存成的名字、明文。
type NewKey = (String, String, crate::compat::config::secret::Secret);

/// 算好的一次存：改的几项、要存的 key、存成了选中的那一家的编号。
type Applied = (Vec<Edit>, Option<NewKey>, String);

/// 加一家：`catalog` 有的照目录加（只用 `key`），没有的是自定义（`id` 不给的照显示名起）。`key`、`key_env` 最多给一个。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewProvider {
    pub catalog: Option<String>,
    pub id: Option<String>,
    pub name: Option<String>,
    pub base_url: Option<String>,
    pub driver: Option<String>,
    pub key: Option<String>,
    pub key_env: Option<String>,
}

/// 改一家：外层 `None` 的不动，内层 `None` 的恢复成不写；给了新的 `key` 的存成新的密钥、换掉引用。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProviderChange {
    pub name: Option<Option<String>>,
    pub base_url: Option<Option<String>>,
    pub driver: Option<Option<String>>,
    pub key: Option<Option<String>>,
}

impl Remote {
    /// 加一家（同设置页「添加供应商」），交回编号。不联网。
    ///
    /// # Errors
    ///
    /// 配置读不懂；目录里没有、接不上；编号不合写法、撞了；值不收；写不进。
    pub fn add(&self, new: NewProvider) -> Result<String, Refused> {
        if new.key.is_some() && new.key_env.is_some() {
            return Err(self.bad_value("keyEnv", "keyEnv"));
        }
        let snapshot = self.read()?;
        let (data, catalog) = self.data(&snapshot);
        let mut form = match &new.catalog {
            Some(vendor) => {
                let listed = catalog.map(|c| c.providers()).unwrap_or_default();
                let found = listed.into_iter().find(|one| one.id == *vendor);
                let found =
                    found.ok_or_else(|| Refused::new("catalog", "unknown_provider", None))?;
                if !found.supported {
                    return Err(self.bad_value("catalog", &found.name));
                }
                if new.key.is_none() && new.key_env.is_none() {
                    return Err(Refused::new("key", "need_key", None));
                }
                forms::vendor(&data, &snapshot.written, vendor, found.name)
            }
            None => {
                let mut form = forms::provider(&data, &snapshot.written, None);
                let id = new.id.clone().unwrap_or_else(|| {
                    let existing: Vec<String> =
                        data.providers.iter().map(|p| p.id.clone()).collect();
                    // 照显示名起（同照目录加时照目录的编号起，`forms::path_name`）；显示名里一个字母、数字都没有的（中文、表情）
                    // 起出来只是一串 `-`，写 `custom`。
                    let base = new
                        .name
                        .as_deref()
                        .filter(|n| n.chars().any(|c| c.is_ascii_alphanumeric()))
                        .unwrap_or("custom");
                    forms::unique(forms::path_name(base), &existing)
                });
                put_text(&mut form, Field::Id, &id);
                put_text(
                    &mut form,
                    Field::Name,
                    new.name.as_deref().unwrap_or_default(),
                );
                put_text(
                    &mut form,
                    Field::BaseUrl,
                    new.base_url.as_deref().unwrap_or_default(),
                );
                put_choice(
                    &mut form,
                    Field::Driver,
                    new.driver.as_deref().unwrap_or_default(),
                );
                form
            }
        };
        match (&new.key, &new.key_env) {
            (_, Some(env)) => {
                put_choice(&mut form, Field::Auth, "env");
                put_text(&mut form, Field::Key, env);
            }
            (Some(key), None) => put_text(&mut form, Field::Key, key),
            (None, None) => {}
        }
        let (edits, secret, id) = self.applied(&form, &data, &snapshot)?;
        self.commit(&snapshot, edits, secret, "id")?;
        Ok(id)
    }

    /// 改一家给了的字段（同设置页编辑一家、按 `s`）。不联网。
    ///
    /// # Errors
    ///
    /// 配置读不懂；没有这一家；值不收；写不进。
    pub fn update(&self, id: &str, change: ProviderChange) -> Result<(), Refused> {
        let snapshot = self.read()?;
        let (data, _) = self.data(&snapshot);
        if data.provider(id).is_none() {
            return Err(Refused::new("id", "unknown_provider", None));
        }
        let mut form = forms::provider(&data, &snapshot.written, Some(id));
        if let Some(name) = &change.name {
            put_text(&mut form, Field::Name, name.as_deref().unwrap_or_default());
        }
        if let Some(url) = &change.base_url {
            put_text(
                &mut form,
                Field::BaseUrl,
                url.as_deref().unwrap_or_default(),
            );
        }
        if let Some(driver) = &change.driver {
            put_choice(
                &mut form,
                Field::Driver,
                driver.as_deref().unwrap_or_default(),
            );
        }
        if let Some(Some(key)) = &change.key {
            put_choice(&mut form, Field::Auth, "secret");
            put_text(&mut form, Field::Key, key);
        }
        let (mut edits, secret, _) = self.applied(&form, &data, &snapshot)?;
        // 给 `null` 的去掉引用（设置页的窗里没有这一下；密钥文件里的照留着，同删一家）。
        if change.key == Some(None) {
            edits.push(Edit::Unset(fill("providers.<id>.key", &[id])));
        }
        self.commit(&snapshot, edits, secret, "id")
    }

    /// 删一家（同设置页「删除」，[`apply::deletes`]）：指着它的默认模型、模型分级一并清掉（DP-1），交回清掉了的配置键（照
    /// `models.chat`、`models.vision`、`models.flagship`、`models.normal`、`models.lite` 的先后）。`forget_key` 的、这一家的
    /// 密钥没有别家引用的，密钥也从密钥文件里删掉。
    ///
    /// # Errors
    ///
    /// 配置读不懂；没有这一家；写不进。
    pub fn remove(&self, id: &str, forget_key: bool) -> Result<Vec<String>, Refused> {
        let snapshot = self.read()?;
        let (data, _) = self.data(&snapshot);
        if data.provider(id).is_none() {
            return Err(Refused::new("id", "unknown_provider", None));
        }
        let deleted = apply::deletes(&Delete::Provider(id.to_string()), &snapshot.written);
        let cleared = cleared_keys(&deleted);
        self.commit(&snapshot, deleted.edits, None, "id")?;
        let own = fill("providers.<id>.key", &[id]);
        let Some(Value::Secret(Reference::Secret(name))) = snapshot.written.get(&own) else {
            return Ok(cleared);
        };
        let shared = snapshot.written.iter().any(|(key, value)| {
            *key != own
                && key.ends_with(".key")
                && matches!(value, Value::Secret(Reference::Secret(other)) if other == name)
        });
        if forget_key && !shared {
            forget(self.paths(), name).map_err(|error| {
                let raw = match error {
                    lm2_core::secrets::Error::Io(raw) => raw,
                    _ => "secrets.toml cannot be edited".to_string(),
                };
                Refused::new("forgetKey", "internal", Some(self.failed(&raw)))
            })?;
        }
        Ok(cleared)
    }

    /// 照编辑窗算要改的几项、新 key 存成什么名字。交回改的几项、要存的 key、存成了选中的那一样（供应商编号）。
    fn applied(
        &self,
        form: &Form,
        data: &crate::settings::models::data::Data,
        snapshot: &crate::compat::settings::Snapshot,
    ) -> Result<Applied, Refused> {
        let texts = &self.texts.models;
        let mut applied = apply::apply(form, data, &snapshot.written).map_err(|(code, name)| {
            let said = Some(texts.error(code).replace("{name}", &name));
            match code {
                "bad_id" => Refused::new("id", "bad_id", said),
                "taken" => Refused::new("id", "id_taken", said),
                "need_key" => Refused::new("keyEnv", "need_key", said),
                "env_like_key" => Refused::new("keyEnv", "env_like_key", said),
                _ => Refused::new("id", "bad_value", said),
            }
        })?;
        let secret = apply::secret(&mut applied, &snapshot.secrets)
            .map_err(|code| Refused::new("key", "bad_value", Some(texts.error(code))))?;
        Ok((applied.edits, secret, applied.select))
    }
}

/// 删一家、一个模型时连带清掉了的配置键（ACP 回答里的 `cleared`）。
pub(super) fn cleared_keys(deleted: &apply::Deleted) -> Vec<String> {
    deleted
        .cleared
        .iter()
        .map(|usage| usage.key().to_string())
        .collect()
}

/// 窗里 `field` 那一行的字换成 `text`（同人在窗里打字）。
pub(super) fn put_text(form: &mut Form, field: Field, text: &str) {
    for row in form.rows.iter_mut().filter(|row| row.field == field) {
        if let Val::Text { text: now, .. } = &mut row.val {
            *now = text.to_string();
        }
    }
}

/// 窗里 `field` 那一行选成 `value`（同人在窗里选；空的是「继承」）。选项里没有的（设置页不列的驱动）加在后面再选，存的时候照
/// 配置项清单不收。
fn put_choice(form: &mut Form, field: Field, value: &str) {
    for row in form.rows.iter_mut().filter(|row| row.field == field) {
        if let Val::Choice { options, at } = &mut row.val {
            if !options.iter().any(|o| o == value) {
                options.push(value.to_string());
            }
            *at = options.iter().position(|o| o == value);
        }
    }
}

/// 从密钥文件里删掉名字是 `name` 的那一个（删一家时 `forgetKey`）：只动那一行，文件照旧 0600；没有这个名字的（连同没有这份文件的）
/// 交回 `false`。原来调核心的 `lm2_core::secrets::forget`，主线 MV-2（2026-12-08）随从 Miyu 导入一起删了，照原样搬到这里（只在
/// Android 的程序和本机的单元测试里编）。
fn forget(paths: &lm2_core::setup::Paths, name: &str) -> Result<bool, lm2_core::secrets::Error> {
    use lm2_core::conf::{self, Failed, Mode};
    use lm2_core::secrets::{self, Error};
    use lm2_core::toml::edit;
    let written = conf::update(&paths.secrets_file(), Mode::Private, &mut |text| {
        if secrets::parse(text)?.get(name).is_none() {
            return Ok(None);
        }
        let path = [name.to_owned()];
        edit::apply(text, edit::Change::Unset(&path))
            .map(Some)
            .map_err(|_| Error::Broken(None))
    });
    match written {
        Ok(forgot) => Ok(forgot),
        Err(Failed::Edit(error)) => Err(error),
        Err(Failed::Read(error)) => Err(Error::Io(error.to_string())),
        Err(Failed::Write(error)) => Err(Error::Io(error.to_string())),
        Err(Failed::Conflict) => Err(Error::Conflict),
    }
}

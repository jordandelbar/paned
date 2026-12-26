//! Languages and servers from installed Zed extensions.
//!
//! Zed's own `ExtensionStore` is not used: on startup it installs, updates and removes extensions
//! in the folder it shares with Zed. This only reads what Zed has already installed.

use std::{borrow::Cow, collections::HashSet, path::PathBuf, sync::Arc};

use anyhow::{Context as _, Result};
use client::Client;
use extension::{ExtensionHostProxy, ExtensionLanguageServerProxy as _};
use extension_host::{
    ExtensionIndex,
    wasm_host::{WasmExtension, WasmHost},
};
use futures::FutureExt as _;
use gpui::{App, Context, Entity};
use language::{
    LanguageConfig, LanguageName, LanguageQueries, LanguageRegistration, LanguageRegistry,
    LoadedLanguage, QueryFileContents, QueryFiles,
};
use managed_resources::ManagedResourceStore;

use crate::app::Root;

pub struct Extensions {
    index: ExtensionIndex,
    proxy: Arc<ExtensionHostProxy>,
    host: Arc<WasmHost>,
    /// Extensions whose code has been started, or has failed to start.
    started: HashSet<Arc<str>>,
}

fn installed_dir() -> PathBuf {
    paths::extensions_dir().join("installed")
}

/// Registers the languages of every installed extension. Grammars load when a file needs them.
pub fn init(
    languages: Arc<LanguageRegistry>,
    fs: Arc<dyn fs::Fs>,
    client: &Client,
    resources: Entity<ManagedResourceStore>,
    cx: &mut App,
) -> Result<Extensions> {
    gpui_tokio::init(cx);
    let path = paths::extensions_dir().join("index.json");
    let index = if path.exists() {
        serde_json::from_slice(&std::fs::read(&path)?)
            .with_context(|| format!("reading {}", path.display()))?
    } else {
        ExtensionIndex::default()
    };

    let grammars = index
        .extensions
        .iter()
        .flat_map(|(id, extension)| {
            let dir = installed_dir().join(id.as_ref()).join("grammars");
            extension
                .manifest
                .grammars
                .keys()
                .map(move |name| (name.clone(), dir.join(format!("{name}.wasm"))))
        })
        .collect();
    languages.register_wasm_grammars(grammars);
    let registrations = index
        .languages
        .iter()
        .map(|(name, entry)| {
            let dir = installed_dir()
                .join(entry.extension.as_ref())
                .join(&entry.path);
            let files = entry.query_files.unwrap_or_else(QueryFiles::all);
            LanguageRegistration {
                name: name.clone(),
                grammar_name: entry.grammar.clone(),
                matcher: entry.matcher.clone(),
                hidden: entry.hidden,
                load: Arc::new(move || {
                    let dir = dir.clone();
                    async move { load_language(dir, files) }.boxed()
                }),
            }
        })
        .collect();
    languages.update_extension_languages(&[], &[], registrations);

    let proxy = Arc::new(ExtensionHostProxy::new());
    language_extension::init(
        language_extension::LspAccess::Noop,
        proxy.clone(),
        languages,
    );
    let work_dir = paths::extensions_dir().join("work");
    let host = WasmHost::new(
        fs,
        client.http_client(),
        resources,
        proxy.clone(),
        work_dir,
        cx,
    );
    Ok(Extensions {
        index,
        proxy,
        host,
        started: HashSet::new(),
    })
}

fn load_language(dir: PathBuf, files: QueryFiles) -> Result<LoadedLanguage> {
    let config = std::fs::read_to_string(dir.join(LanguageConfig::FILE_NAME))?;
    let queries = files.query_files().filter_map(|file| {
        let text = std::fs::read_to_string(dir.join(file.file_name())).ok()?;
        Some(QueryFileContents::new(file, Cow::Owned(text)))
    });
    Ok(LoadedLanguage {
        config: LanguageConfig::from_toml(&config)?,
        queries: LanguageQueries::from_files(queries),
        context_provider: None,
        toolchain_provider: None,
        manifest_name: None,
    })
}

impl Root {
    /// Starts the extensions that have a server for `language`. Zed's project then connects open
    /// buffers to them. Compiling an extension takes a while, so each waits until it is needed.
    pub fn start_extensions(&mut self, language: &LanguageName, cx: &mut Context<Self>) {
        let Some(extensions) = self.extensions.as_mut() else {
            return;
        };
        for (id, entry) in &extensions.index.extensions {
            let manifest = entry.manifest.clone();
            let serves_language = manifest
                .language_servers
                .values()
                .any(|server| server.languages().into_iter().any(|name| name == *language));
            if !serves_language || !extensions.started.insert(id.clone()) {
                continue;
            }
            let host = extensions.host.clone();
            let proxy = extensions.proxy.clone();
            let dir = installed_dir().join(id.as_ref());
            cx.spawn(async move |this, cx| {
                match WasmExtension::load(&dir, &manifest, host, cx).await {
                    Ok(extension) => {
                        let extension = Arc::new(extension);
                        for (server, config) in &manifest.language_servers {
                            for language in config.languages() {
                                proxy.register_language_server(
                                    extension.clone(),
                                    server.clone(),
                                    language,
                                );
                            }
                        }
                    }
                    Err(error) => {
                        this.update(cx, |this, cx| {
                            this.notice = format!("extension {}: {error:#}", manifest.id);
                            cx.notify();
                        })
                        .ok();
                    }
                }
            })
            .detach();
        }
    }
}

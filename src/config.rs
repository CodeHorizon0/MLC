use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, Clone)]
pub struct KernelConfig {
    pub base_dir: PathBuf,
    pub python_enabled: bool,
    pub js_enabled: bool,
    pub ts_enabled: bool,
    pub lua_enabled: bool,
    /// Allow inline code to request local sources under the selected working directory.
    pub allow_inline_modules: bool,
    pub max_parallel: usize,
    pub timeout: Duration,
    pub memory_bytes: usize,
    pub max_output_bytes: usize,
    pub max_source_bytes: usize,
    pub max_modules: usize,
    /// Trusted absolute path to the CPython executable.
    pub python_executable: Option<PathBuf>,
    /// Trusted absolute path to the companion binary.
    pub worker_executable: Option<PathBuf>,
}
impl Default for KernelConfig {
    fn default() -> Self {
        Self {
            base_dir: PathBuf::from("."),
            python_enabled: true,
            js_enabled: true,
            ts_enabled: true,
            lua_enabled: true,
            allow_inline_modules: false,
            max_parallel: std::thread::available_parallelism()
                .map_or(1, usize::from)
                .min(4),
            timeout: Duration::from_secs(3),
            memory_bytes: 256 << 20,
            max_output_bytes: 256 << 10,
            max_source_bytes: 4 << 20,
            max_modules: 128,
            python_executable: None,
            worker_executable: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    Python,
    Js,
    Ts,
    Lua,
}
impl Language {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Python => "python",
            Self::Js => "js",
            Self::Ts => "ts",
            Self::Lua => "lua",
        }
    }
    pub fn extension(self) -> &'static str {
        if self == Self::Python {
            "py"
        } else {
            self.as_str()
        }
    }
    pub fn from_path(path: impl AsRef<Path>) -> Option<Self> {
        match path.as_ref().extension()?.to_str()? {
            "py" => Some(Self::Python),
            "js" | "mjs" => Some(Self::Js),
            "ts" | "mts" => Some(Self::Ts),
            "lua" => Some(Self::Lua),
            _ => None,
        }
    }
}
#[derive(Debug, Clone)]
pub enum ScriptInput {
    Code(String),
    Path(PathBuf),
}
impl ScriptInput {
    pub fn from_source(input: impl AsRef<str>, _base: impl AsRef<Path>) -> Self {
        let raw = input.as_ref();
        if !raw.contains(['\n', '\r']) && Language::from_path(raw.trim()).is_some() {
            Self::Path(raw.trim().into())
        } else {
            Self::Code(raw.into())
        }
    }
}
pub trait ScriptInputSource {
    fn into_script_input(self, base: &Path) -> ScriptInput;
}
impl ScriptInputSource for ScriptInput {
    fn into_script_input(self, _: &Path) -> ScriptInput {
        self
    }
}
macro_rules! inputs {
    ($($t:ty),*) => { $(impl ScriptInputSource for $t {
        fn into_script_input(self,base:&Path)->ScriptInput{ScriptInput::from_source(self,base)}
    })* }
}
inputs!(String, &String, &str);
impl ScriptInputSource for PathBuf {
    fn into_script_input(self, _: &Path) -> ScriptInput {
        ScriptInput::Path(self)
    }
}
impl ScriptInputSource for &Path {
    fn into_script_input(self, _: &Path) -> ScriptInput {
        ScriptInput::Path(self.into())
    }
}
impl ScriptInputSource for &PathBuf {
    fn into_script_input(self, _: &Path) -> ScriptInput {
        ScriptInput::Path(self.clone())
    }
}
#[derive(Debug, Clone)]
pub struct RunRequest {
    pub language: Language,
    pub input: ScriptInput,
    pub working_dir: Option<PathBuf>,
}
impl RunRequest {
    pub fn code(language: Language, code: impl Into<String>) -> Self {
        Self {
            language,
            input: ScriptInput::Code(code.into()),
            working_dir: None,
        }
    }
    pub fn path(language: Language, path: impl Into<PathBuf>) -> Self {
        Self {
            language,
            input: ScriptInput::Path(path.into()),
            working_dir: None,
        }
    }
}
#[derive(Debug, Clone)]
pub struct RunReport {
    pub language: Language,
    pub entry_path: PathBuf,
    pub discovered_modules: Vec<String>,
    pub stdout: String,
    pub stderr: String,
    pub elapsed: Duration,
}

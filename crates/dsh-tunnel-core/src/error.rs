use serde::Serialize;
pub type Result<T> = std::result::Result<T, Error>;

// Only fixed messages and validated port numbers can cross the IPC boundary.
macro_rules! messages {
 ($($id:ident => $text:literal),+ $(,)?) => {
 #[derive(Debug,Clone,Copy,PartialEq,Eq)]
 pub enum Error { Internal,Occupied(u16),Taken(u16),Assigned(u16),$($id),+ }
 impl Error {
 pub fn text(self)->String {match self {
 Self::Internal=>String::new(),
 Self::Occupied(p)=>format!("本地端口 {p} 已被其他程序占用"),
 Self::Taken(p)=>format!("本地端口 {p} 已被占用，请换一个端口"),
 Self::Assigned(p)=>format!("本地端口 {p} 已分配给其他主机"),
 $(Self::$id=>$text.into()),+
 }}
 #[cfg(test)] pub(crate) fn all()->Vec<Self>{vec![Self::Occupied(1),Self::Taken(2),Self::Assigned(3),$(Self::$id),+]}
 }
 };
}
messages! {
    Name => "请填写显示名称",
    LongName => "显示名称太长",
    Host => "请填写SSH 地址",
    LongHost => "SSH 地址太长",
    LongUser => "SSH 用户太长",
    BadHost => "SSH 地址格式不正确",
    BadUser => "SSH 用户格式不正确",
    SshPort => "SSH 端口必须是 1–65535 之间的整数",
    RemotePort => "DSH 端口必须是 1–65535 之间的整数",
    LocalPort => "本地端口必须是 1–65535 之间的整数",
    Duplicate => "主机标识重复",
    NoLocal => "缺少本机 DSH 配置",
    ReadOnly => "主机配置当前为只读，请先修复配置文件",
    PortBusy => "请先停止本机 DSH，再修改启动端口",
    CommandBusy => "请先停止本机 DSH，再修改启动命令",
    Empty => "DSH 启动命令不能为空",
    Long => "DSH 启动命令过长",
    Line => "DSH 启动命令只能填写一行",
    Quote => "DSH 启动命令的引号没有闭合",
    Disconnect => "请先断开连接，再修改连接设置",
    Connect => "请先连接，再打开 DSH",
    NotRunning => "本机 DSH 尚未启动",
    Unrelated => "当前端口不是可用的 DSH 服务",
    NoLink => "无法获取有效访问链接，请从启动 DSH 的终端获取当前链接",
    Missing => "本机未安装 DSH",
    Npx => "未找到 npx，请先安装 Node.js",
    Network => "DSH 下载失败，请检查网络连接",
    DownloadTimeout => "DSH 下载超时，请检查网络连接",
    Busy => "本机 DSH 正在切换状态，请稍后再试",
    OtherPort => "本机 DSH 正在使用另一个端口启动",
    External => "无法停止：DSH 由其他程序启动",
    NoPort => "没有可用的本地端口",
    Start => "DSH 启动失败",
    Timeout => "DSH 启动超时",
    Stop => "DSH 停止失败",
    NoResponse => "DSH 没有响应",
    Stopped => "DSH 已停止",
    SshStart => "无法启动 SSH",
    Auth => "SSH 认证失败",
    Refused => "SSH 连接被拒绝",
    HostKey => "SSH 主机密钥未确认",
    Unreachable => "SSH 主机不可达",
    Lost => "SSH 连接已中断",
    Ended => "SSH 连接已结束",
    SshStop => "SSH 断开失败",
    User => "首次配对需要填写 SSH 用户",
    Password => "请输入 SSH 登录密码",
    LongPassword => "SSH 登录密码太长",
    Confirm => "请确认 SSH 主机指纹",
    Changed => "SSH 主机指纹已变化，请重新确认",
    Login => "SSH 用户名或密码不正确",
    Pair => "SSH 配对失败",
    Verify => "公钥已写入，但 SSH 公钥登录验证失败。Windows 管理员请检查 administrators_authorized_keys。",
    Scan => "无法读取 SSH 主机密钥",
    Config => "无法解析 SSH 主机配置",
    ConfigTimeout => "读取 SSH 主机配置超时",
    ReadConfig => "无法读取 SSH 主机配置",
    Trust => "无法读取 SSH 主机信任记录",
    Identity => "无法生成客户端 SSH 密钥",
    OpenSsh => "系统缺少 OpenSSH 工具",
    Dns => "找不到 SSH 主机",
    InstallBusy => "请先停止本机 DSH，再安装配套插件",
    UninstallBusy => "请先停止本机 DSH，再卸载配套插件",
    Package => "配套插件安装包不可用，请重新安装 DSH Tunnel",
    Installer => "无法启动 DSH 插件安装程序",
    Database => "DSH 插件存储不可写",
    Permission => "DSH 插件目录不可写",
    Manifest => "DSH 插件配置不可用",
    Init => "DSH Web 配置初始化失败",
    Archive => "配套插件安装包格式不正确",
    Install => "配套插件安装失败",
    InstallTimeout => "配套插件安装超时",
    InvalidInstall => "配套插件安装后未能验证",
    Uninstall => "配套插件卸载失败",
    InvalidRemoval => "配套插件卸载后未能验证",
}
impl From<std::io::Error> for Error {
    fn from(_: std::io::Error) -> Self {
        Self::Internal
    }
}
impl Serialize for Error {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        if *self == Self::Internal {
            serde_json::json!({"kind":"internal"})
        } else {
            serde_json::json!({"kind":"user","message":self.text()})
        }
        .serialize(s)
    }
}
#[test]
fn ipc_never_contains_raw_diagnostics() {
    let e = Error::from(std::io::Error::other("private diagnostics"));
    assert_eq!(serde_json::to_string(&e).unwrap(), r#"{"kind":"internal"}"#);
    assert_eq!(
        serde_json::to_value(Error::Stop).unwrap()["message"],
        "DSH 停止失败"
    );
}
#[test]
fn whitelist_matches_all_errors() {
    let whitelist = include_str!("../../../ui/user-message.js");
    let patterns = regex::RegexSet::new(whitelist.lines().filter_map(|s| {
        s.trim()
            .strip_prefix('/')
            .and_then(|s| s.strip_suffix("/,"))
    }))
    .unwrap();
    for error in Error::all() {
        assert!(patterns.is_match(&error.text()), "{error:?}")
    }
}

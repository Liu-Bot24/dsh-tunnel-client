use crate::service::Snapshot;
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Node {
    pub label: String,
    pub action: Option<String>,
    pub children: Vec<Node>,
}
fn item(label: &str, id: &str) -> Node {
    Node {
        label: label.into(),
        action: (!id.is_empty()).then(|| id.into()),
        children: vec![],
    }
}
fn menu(label: &str, children: Vec<Node>) -> Node {
    Node {
        children,
        ..item(label, "")
    }
}
pub fn model(s: &Snapshot) -> Vec<Node> {
    let local = &s.local_dsh;
    let actions = match local.state {
        "starting" => vec![item("正在启动…", "")],
        "stopping" => vec![item("正在停止…", "")],
        "error" if local.owned => vec![item("重试停止", "local-stop")],
        "running" => vec![
            item("打开 WebUI", "local-open"),
            if local.owned {
                item("停止", "local-stop")
            } else {
                item("由其他程序启动", "")
            },
        ],
        _ => vec![item("启动并打开", "local-start")],
    };
    let mut remotes = vec![];
    for e in s.endpoints.iter().filter(|e| !e.is_local()) {
        let t = s.tunnels.iter().find(|t| t.endpoint_id == e.id);
        let action = |name: &str, id: &str| item(name, &format!("{id}:{}", e.id));
        let entries = match t.map(|t| t.state) {
            Some("starting") => vec![item("连接中…", "")],
            Some("stopping") => vec![item("断开中…", "")],
            Some("error") if t.unwrap().active => vec![action("重试断开", "stop")],
            Some("connected") => vec![action("打开 DSH", "open"), action("断开", "stop")],
            _ => vec![action("连接并打开", "start")],
        };
        remotes.push(menu(&e.name, entries))
    }
    if remotes.is_empty() {
        remotes.push(item("没有远程主机", ""))
    }
    vec![
        item("显示 DSH Tunnel", "show"),
        item("", ""),
        menu(&s.endpoints[0].name, actions),
        menu("远程主机", remotes),
        item("", ""),
        item("退出 DSH Tunnel", "quit"),
    ]
}

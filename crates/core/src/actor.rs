//! Who is speaking. The interface says it, never the caller.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActorKind {
    Agent,
    Person,
    /// The server itself, for what it puts into a new lake.
    Server,
}

impl ActorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ActorKind::Agent => "agent",
            ActorKind::Person => "person",
            ActorKind::Server => "server",
        }
    }
}

/// Who a call speaks as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    pub kind: ActorKind,
    pub id: String,
}

impl Actor {
    /// The server itself.
    pub fn server() -> Actor {
        Actor {
            kind: ActorKind::Server,
            id: "glossdb".to_string(),
        }
    }

    /// The author a snapshot records: `agent:<id>`, `person:<id>` or `server:<id>`.
    pub fn author(&self) -> String {
        format!("{}:{}", self.kind.as_str(), self.id)
    }
}

/// The caller an interface stamped on a request.
#[derive(Debug, Clone)]
pub struct Caller(pub Actor);

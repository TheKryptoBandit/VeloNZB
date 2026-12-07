use thiserror::Error;

pub type Result<T> = std::result::Result<T, VeloError>;

#[derive(Debug, Error)]
pub enum VeloError {
    #[error("configuration error: {0}")]
    Config(String),

    #[error("NZB parse error: {0}")]
    NzbParse(String),

    #[error("yEnc decode error: {0}")]
    YencDecode(String),

    #[error("yEnc CRC32 mismatch: expected {expected:#010x}, got {actual:#010x}")]
    YencCrcMismatch { expected: u32, actual: u32 },

    #[error("PAR2 error: {0}")]
    Par2(String),

    #[error("NNTP protocol error: {0}")]
    NntpProtocol(String),

    #[error("NNTP authentication failed for server {server}: {message}")]
    NntpAuth { server: String, message: String },

    #[error("article not found: {0}")]
    ArticleNotFound(String),

    #[error("server connection pool exhausted or unavailable: {0}")]
    ServerUnavailable(String),

    #[error("rule engine error: {0}")]
    Rule(String),

    #[error("not found: {0}")]
    NotFound(String),

    #[error("rejected by rule '{rule}': {reason}")]
    RejectedByRule { rule: String, reason: String },

    #[error("duplicate download: {0}")]
    Duplicate(String),

    #[error("external tool error ({tool}): {message}")]
    ExternalTool { tool: String, message: String },

    #[error("database error: {0}")]
    Database(String),

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("TLS error: {0}")]
    Tls(String),

    #[error("timeout: {0}")]
    Timeout(String),

    #[error("cancelled")]
    Cancelled,
}

//! Núcleo de Estafeta: modelo, variables, cliente HTTP, importación de
//! Postman/cURL, WebSocket, gRPC y guardado. Lo usan tanto la app de escritorio como la CLI.

pub mod curl;
pub mod grpc;
pub mod http;
pub mod model;
pub mod net;
pub mod postman;
pub mod script;
pub mod store;
pub mod tls;
pub mod urlparts;
pub mod vars;
pub mod ws;

pub use http::{HttpClient, HttpError, ResponseData};
pub use model::*;
pub use vars::VarScope;

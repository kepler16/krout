//! What is on disk: namespace files, the state file, and how they are read
//! and edited.

mod edit;
mod load;
mod model;
mod names;
mod state;
mod target;

pub use edit::{EndpointSpec, NamespaceFile, RouteSpec, remove_namespace};
pub use load::{Loader, load, load_namespace, load_namespaces, parse_namespace};
pub use model::{Config, Endpoint, EndpointDetail, Namespace, Route, Service};
pub use names::{DEFAULT_NAMESPACE, qualified, validate_name};
pub use state::{ServiceState, State, load_state, update_state};
pub use target::{Protocol, Target};

#![forbid(unsafe_code)]

//! The chat models: the clients of the hosted ones, the servers on this machine, and the files
//! a model on this machine arrives by. The catalogue of what can run here is compiled in, and
//! it grows by what the user picks from the Hugging Face Hub.
//!
//! - [`local`]: the servers, served by mistral.rs and started the first time one is needed.
//! - [`models`]: which models this machine can run, pinned file by file, and which are here.
//! - [`model`]: a client for a model, and an agent under construction on it.
//! - [`fetch`]: a file as its release publishes it, downloaded, resumed and checked.
//! - [`machine`]: what this machine has, and how a model of a given size sits in it.
//! - [`hub`]: what the Hugging Face Hub offers for this engine, as the search and an install
//!   read it.

pub mod fetch;
pub mod hub;
pub mod local;
pub mod machine;
pub mod model;
pub mod models;

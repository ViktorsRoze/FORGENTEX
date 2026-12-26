//! The language's built-in functions, grouped by domain.
//!
//! These were one 4,600-line `match` inside `Interpreter::eval_runtime_intrinsic`,
//! where every new built-in made the hardest-to-review function in the
//! interpreter longer. Each domain is now its own file with its own `match`;
//! a name a domain does not own falls through to `Ok(None)`. Every built-in
//! name belongs to exactly one domain, so the order the dispatcher asks them
//! in cannot change which arm answers.

mod agent;
mod concurrency;
mod console;
mod core;
mod crypto;
mod files;
mod host;
mod library;
mod network;
mod sections;
mod serialize;
mod world;

//! How the bots chat without a language model (`bot/talk/`): they read what is said, choose an answer and write it like people.
//!
//! `nlu` reads a message, `persona` holds a bot's lasting ways of writing, `grammar` and `style` build its lines, `intent` finds the requests.

pub mod facts;
pub mod grammar;
pub mod intent;
pub mod knowledge;
pub mod lexicon;
pub mod nlu;
pub mod persona;
pub mod style;
pub mod text;

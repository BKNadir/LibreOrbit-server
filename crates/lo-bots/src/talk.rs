//! How the bots chat without a language model (`bot/talk/`): they read what is said, choose an answer and write it like people.
//!
//! `chat` keeps the lines that wait and hears the players, `dialog` answers, `topics` and `moments` make the bots talk by themselves,
//! `requests` decides about what a player asks, `orders` reads orders, `moderation` keeps the peace.
//!
//! `nlu` reads a message, `persona` holds a bot's lasting ways of writing, `grammar` and `style` build its lines, `intent` finds the requests.

mod alike;
pub mod chat;
pub mod dialog;
pub mod facts;
pub mod grammar;
pub mod intent;
pub mod knowledge;
pub mod lexicon;
pub mod moderation;
mod moments;
pub mod nlu;
pub mod orders;
pub mod persona;
pub(crate) mod requests;
pub mod style;
pub mod text;
mod topics;

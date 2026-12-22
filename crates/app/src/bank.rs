//! Importing the transactions of a bank or broker from the file it exports.
//!
//! No bank's format is built in: [`sheet`] reads any CSV or Excel file, [`mapping`] guesses
//! which column holds what and lets the user correct it, and [`review`] turns the rows into
//! trades and holds back every row it is not sure about.

pub mod mapping;
pub mod review;
pub mod sheet;
pub mod values;

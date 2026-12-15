// `<VisitCount/>`: the count as a page shows it
mod visit_count;
// `<VisitRecorder/>`: the control announcing each page load, and a
// terminal's in-world record of its own
mod visit_recorder;
pub use visit_count::*;
pub(crate) use visit_recorder::record_terminal_load;
pub use visit_recorder::*;

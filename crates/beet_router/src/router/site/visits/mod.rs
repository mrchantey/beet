// `VisitCounter`: the page loads recorded, with a receipt per load
mod visit_counter;
// `<VisitCount/>`: the count as a page shows it
mod visit_count;
// `<VisitRecorder/>`: the control announcing each page load
mod visit_recorder;
// `<RecordVisit/>`: the route recording one, and a terminal's in-world record
mod record_visit;
pub use record_visit::RecordVisit;
pub(crate) use record_visit::record_terminal_load;
pub use visit_count::*;
pub use visit_counter::*;
pub use visit_recorder::*;

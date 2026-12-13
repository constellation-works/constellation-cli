//! What the `hub` and `node` handlers share: their outcomes are the same
//! shapes, so they become the same payloads.

use constellation_core::app::hub::{RemoveReport, SetupReport, UpdateReport, WorkspaceDetail};

use crate::output::{
    Output, Payload, RemovePayload, SetupPayload, UpdatePayload, WorkspacePayload,
};

/// An `init` or `register` report as output, with its notice.
pub(crate) fn setup(report: &SetupReport) -> Output {
    let payload = SetupPayload::from(report);
    let notice = payload.notice();
    Output {
        notice,
        ..Output::new(Payload::Setup(payload))
    }
}

/// One workspace in detail as output.
pub(crate) fn detail(detail: &WorkspaceDetail) -> Output {
    Output::new(Payload::Workspace(WorkspacePayload::from(detail)))
}

/// An `update` report as output, with its notice.
pub(crate) fn update(report: &UpdateReport) -> Output {
    let payload = UpdatePayload::from(report);
    let notice = payload.notice();
    Output {
        notice,
        ..Output::new(Payload::Update(payload))
    }
}

/// A `remove` report as output, with its notice.
pub(crate) fn remove(report: &RemoveReport) -> Output {
    let payload = RemovePayload::from(report);
    let notice = payload.notice();
    Output {
        notice,
        ..Output::new(Payload::Remove(payload))
    }
}

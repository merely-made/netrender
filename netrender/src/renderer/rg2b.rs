use crate::vello_backends::VelloBackend;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum RasterExecutionBoundary {
    OpaqueSubmission,
    EncoderParticipation,
    ReadyUploadImport,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) struct RasterExecution {
    pub(crate) backend: VelloBackend,
    pub(crate) boundary: RasterExecutionBoundary,
}

#[allow(dead_code)]
impl RasterExecution {
    pub(crate) const fn classic() -> Self {
        Self {
            backend: VelloBackend::Classic,
            boundary: RasterExecutionBoundary::OpaqueSubmission,
        }
    }

    pub(crate) const fn hybrid() -> Self {
        Self {
            backend: VelloBackend::Hybrid,
            boundary: RasterExecutionBoundary::EncoderParticipation,
        }
    }

    pub(crate) const fn cpu() -> Self {
        Self {
            backend: VelloBackend::Cpu,
            boundary: RasterExecutionBoundary::ReadyUploadImport,
        }
    }

    pub(crate) const fn boundary_name(self) -> &'static str {
        match self.boundary {
            RasterExecutionBoundary::OpaqueSubmission => "opaque_submission",
            RasterExecutionBoundary::EncoderParticipation => "encoder_batch",
            RasterExecutionBoundary::ReadyUploadImport => "ready_upload_import",
        }
    }

    pub(crate) fn dump(self) -> String {
        format!(
            "rasterizer={:?} execution_boundary={}",
            self.backend,
            self.boundary_name()
        )
    }
}

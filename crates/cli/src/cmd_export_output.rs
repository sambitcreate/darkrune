//! `rd export` Process Recipe output flags (ICC embedding, output scaling, output sharpening,
//! image/logo watermark), flattened into `ExportArgs` and applied onto [`ExportOptions`].

use clap::Args;
use rune_editor_decode::ExportOptions;

use crate::CliError;

#[derive(Args, Debug, Default, Clone)]
pub struct OutputArgs {
    /// Do not embed the ICC output profile (embedded by default, even with `--strip-metadata`,
    /// because it is color data rather than camera metadata).
    #[arg(long)]
    pub no_icc: bool,
}

impl OutputArgs {
    /// Validates the flags and applies them onto `opts`.
    pub fn apply(&self, opts: &mut ExportOptions) -> Result<(), CliError> {
        if self.no_icc {
            opts.embed_icc = false;
        }
        Ok(())
    }
}

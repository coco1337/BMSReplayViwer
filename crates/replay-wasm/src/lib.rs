use replay_core::{AnalysisOptions, Error, PreparedReplay, prepare};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct BrowserReplay(PreparedReplay);

#[wasm_bindgen]
impl BrowserReplay {
    #[wasm_bindgen(constructor)]
    pub fn new(chart: &[u8], replay: &[u8]) -> Result<BrowserReplay, JsValue> {
        Ok(Self(prepare(chart, replay).map_err(browser_error)?))
    }

    pub fn timeline(&self) -> Result<String, JsValue> {
        serde_json::to_string(&self.0).map_err(serialization_error)
    }

    pub fn audio_plan(&self) -> Result<String, JsValue> {
        serde_json::to_string(self.0.audio()).map_err(serialization_error)
    }

    pub fn align(&self, tolerance_ms: f64, offset_ms: f64) -> Result<String, JsValue> {
        let result = self
            .0
            .align(AnalysisOptions {
                tolerance_ms,
                offset_ms,
            })
            .map_err(browser_error)?;
        serde_json::to_string(&result).map_err(serialization_error)
    }
}

fn browser_error(error: Error) -> JsValue {
    let message = match &error {
        Error::HashMismatch { .. } => {
            "SHA-256 mismatch. Select the original chart for this replay."
        }
        Error::Limit(_) => {
            "The file size, event count, or amount of analysis exceeds the supported limit."
        }
        Error::Chart { .. } => "Invalid chart format.",
        Error::UnsupportedChart { .. } => "This chart format is not supported.",
        Error::UnsupportedRandom(_) | Error::UnsupportedKey(_) => {
            "This replay mode is not supported."
        }
        Error::Options(_) => "Check the input offset and matching tolerance.",
        _ => "Could not read the replay.",
    };
    JsError::new(&format!("{message} ({error})")).into()
}

fn serialization_error(error: serde_json::Error) -> JsValue {
    JsError::new(&format!("Could not read the analysis result. ({error})")).into()
}

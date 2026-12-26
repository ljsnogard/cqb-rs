//! cqb_graph 的异步分析任务客户端：提交、轮询并下载报告。

use std::{fs, path::Path, time::Duration};

use cqb_http::client::UdsClient;
use serde_json::{Value, json};

use crate::{
    Result_,
    options::{Options_, ReportFormat_},
    params::{AnalysisParams_, params_value_},
};

/// 从错误响应体提取错误文本。
pub(super) fn error_message_(body_: &[u8]) -> String {
    serde_json::from_slice::<Value>(body_)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|error| error.as_str())
                .map(str::to_string)
        })
        .unwrap_or_else(|| String::from_utf8_lossy(body_).to_string())
}

/// 读取已完成任务的结果 JSON/SARIF 字节。
async fn fetch_result_(
    client_: &UdsClient,
    job_id_: &str,
    format_: &str,
) -> Result_<Vec<u8>> {
    let response = client_
        .get(&format!("/analysis/jobs/{job_id_}/result?format={format_}"))
        .await?;
    if !(200u16..300u16).contains(&response.status) {
        return Err(format!(
            "读取分析结果失败（HTTP {}）：{}",
            response.status,
            error_message_(&response.body)
        )
        .into());
    }
    Ok(response.body)
}

/// 作为推荐客户端，向 cqb_svr 提交异步分析任务、轮询并下载结果。
pub(super) async fn run_async_report_(
    options_: &Options_,
    params_: &AnalysisParams_,
    socket_: &Path,
) -> Result_<()> {
    let Some(report_path) = options_.report_.as_ref() else {
        return Err("--async 需要 --report".into());
    };
    let contract_value = if let Some(path) = &options_.contract_ {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("读取契约 {} 失败：{error}", path.display()))?;
        Some(
            serde_json::from_str::<Value>(&text)
                .map_err(|error| format!("解析契约 {} 失败：{error}", path.display()))?,
        )
    } else {
        None
    };
    let request = json!({
        "revision": options_.rev_,
        "params": params_value_(params_),
        "contract": contract_value,
    });
    let body = serde_json::to_vec(&request)?;
    let client = UdsClient::new(socket_);
    let response = client.post("/analysis/jobs", &body).await?;
    if !(200u16..300u16).contains(&response.status) {
        return Err(format!(
            "提交分析任务失败（HTTP {}）：{}",
            response.status,
            error_message_(&response.body)
        )
        .into());
    }
    let submitted: Value = serde_json::from_slice(&response.body)
        .map_err(|error| format!("解析分析任务响应失败：{error}"))?;
    let Some(job_id) = submitted
        .get("job_id")
        .and_then(|value| value.as_str())
        .map(str::to_string)
    else {
        return Err("分析任务响应缺少 job_id".into());
    };
    eprintln!("cqb_graph: 已提交分析任务 {job_id}");
    let mut current = submitted;
    loop {
        let status_name = current
            .get("status")
            .and_then(|value| value.as_str())
            .unwrap_or("");
        match status_name {
            "succeeded" => break,
            "failed" | "cancelled" => {
                let message = current
                    .get("error")
                    .and_then(|value| value.as_str())
                    .unwrap_or("分析任务未成功");
                return Err(format!(
                    "分析任务 {job_id} 状态 {status_name}：{message}"
                )
                .into());
            }
            _ => {
                compio::time::sleep(Duration::from_millis(100)).await;
                let response = client.get(&format!("/analysis/jobs/{job_id}")).await?;
                if !(200u16..300u16).contains(&response.status) {
                    return Err(format!(
                        "查询分析任务失败（HTTP {}）：{}",
                        response.status,
                        error_message_(&response.body)
                    )
                    .into());
                }
                current = serde_json::from_slice(&response.body)
                    .map_err(|error| format!("解析任务状态失败：{error}"))?;
            }
        }
    }
    if let Some(parent) = report_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let sarif_path = report_path.with_extension("sarif");
    match options_.format_ {
        ReportFormat_::Json => {
            fs::write(report_path, fetch_result_(&client, &job_id, "json").await?)?;
        }
        ReportFormat_::Sarif => {
            fs::write(report_path, fetch_result_(&client, &job_id, "sarif").await?)?;
        }
        ReportFormat_::Both => {
            fs::write(report_path, fetch_result_(&client, &job_id, "json").await?)?;
            fs::write(&sarif_path, fetch_result_(&client, &job_id, "sarif").await?)?;
        }
    }
    eprintln!(
        "cqb_graph: 分析任务 {job_id} 完成，已写入 {}",
        report_path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests_ {
    use super::*;

    /// 测试目标：错误响应体优先提取 JSON 的 `error` 字段，非法 JSON 回退原文。
    /// Test goal: error response extraction prefers the JSON `error` field and falls back to
    /// raw text for invalid JSON.
    ///
    /// - 手段：对合法 JSON 错误体与普通文本分别调用 `error_message_`。
    /// - 判定：合法 JSON 返回字段文本，普通文本原样返回。
    /// - Method: call `error_message_` with a valid JSON error body and with plain text.
    /// - Verdict: valid JSON returns the field text and plain text is returned unchanged.
    #[test]
    fn error_message_reads_json_or_raw_text_() {
        assert_eq!(error_message_(b"{\"error\":\"boom\"}"), "boom");
        assert_eq!(error_message_(b"plain failure"), "plain failure");
    }
}

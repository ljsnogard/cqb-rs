//! cqb_graph 的异步分析任务客户端：提交、轮询并下载报告。

use std::fs;

use serde_json::{Value, json};

use crate::{
    Result_,
    client::Client_,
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

/// 作为推荐客户端，向 cqb_svr 提交异步分析任务、轮询并下载结果。
pub(super) fn run_async_report_(
    options_: &Options_,
    params_: &AnalysisParams_,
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
    let client = Client_::new_(options_.socket_.clone(), None);
    let (status, response) = client.post_("/analysis/jobs", &body)?;
    if !(200u16..300u16).contains(&status) {
        return Err(format!(
            "提交分析任务失败（HTTP {status}）：{}",
            error_message_(&response)
        )
        .into());
    }
    let submitted: Value = serde_json::from_slice(&response)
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
                std::thread::sleep(std::time::Duration::from_millis(100));
                let (code, body) = client.get_(&format!("/analysis/jobs/{job_id}"))?;
                if !(200u16..300u16).contains(&code) {
                    return Err(format!(
                        "查询分析任务失败（HTTP {code}）：{}",
                        error_message_(&body)
                    )
                    .into());
                }
                current = serde_json::from_slice(&body)
                    .map_err(|error| format!("解析任务状态失败：{error}"))?;
            }
        }
    }
    let fetch = |format_: &str| -> Result_<Vec<u8>> {
        let (code, body) =
            client.get_(&format!("/analysis/jobs/{job_id}/result?format={format_}"))?;
        if !(200u16..300u16).contains(&code) {
            return Err(format!(
                "读取分析结果失败（HTTP {code}）：{}",
                error_message_(&body)
            )
            .into());
        }
        Ok(body)
    };
    if let Some(parent) = report_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let sarif_path = report_path.with_extension("sarif");
    match options_.format_ {
        ReportFormat_::Json => {
            fs::write(report_path, fetch("json")?)?;
        }
        ReportFormat_::Sarif => {
            fs::write(report_path, fetch("sarif")?)?;
        }
        ReportFormat_::Both => {
            fs::write(report_path, fetch("json")?)?;
            fs::write(&sarif_path, fetch("sarif")?)?;
        }
    }
    eprintln!(
        "cqb_graph: 分析任务 {job_id} 完成，已写入 {}",
        report_path.display()
    );
    Ok(())
}

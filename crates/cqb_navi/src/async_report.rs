//! cqb_graph 的异步分析任务客户端：提交、轮询并下载报告。

use core::alloc::{Allocator, AllocatorClone};
use std::{
    alloc::Global,
    fs,
    path::Path,
    time::Duration,
};

use abs_denco::message::{OptionRepr, UnknownPolicy};
use cqb_core::indexing::ErrorResponse;
use cqb_http::client::UdsClient;
use denco_macro::{Decode, Encode};

use crate::{
    Result_,
    contract::{load_contract_, report_contract_},
    options::{Options_, ReportFormat_},
    params::{AnalysisParams_, params_report_},
    report::{ReportContract_, ReportParams_, decode_json_, encode_json_},
};

/// 提交分析任务的静态请求体。
#[derive(Encode)]
struct AnalysisJobRequest_<A: Allocator = Global> {
    #[denco(rename = "revision")]
    revision_: Option<abs_str::String<A>>,
    #[denco(rename = "params")]
    params_: ReportParams_<A>,
    #[denco(rename = "contract")]
    contract_: Option<ReportContract_<A>>,
}

/// 分析任务状态响应的静态视图；未知字段跳过。
#[derive(Decode)]
struct JobStatusResponse_<A: Allocator = Global> {
    #[denco(rename = "job_id")]
    job_id_: abs_str::String<A>,
    #[denco(rename = "status")]
    status_: abs_str::String<A>,
    #[denco(rename = "error")]
    error_: Option<abs_str::String<A>>,
}

/// 从错误响应体提取错误文本。
///
/// 错误文本属于网络错误边界，使用 `Global` 解码并返回标准 `String`，不进入泛型
/// 分析结果。
pub(super) fn error_message_(body_: &[u8]) -> String {
    cqb_http::wire::decode_json::<ErrorResponse<Global>>(body_, Global)
        .map(|response| response.error.as_str().to_owned())
        .unwrap_or_else(|_| String::from_utf8_lossy(body_).to_string())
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
pub(super) async fn run_async_report_<A: AllocatorClone>(
    options_: &Options_<A>,
    params_: &AnalysisParams_<A>,
    socket_: &Path,
    alloc_: &A,
) -> Result_<()> {
    let Some(report_path) = options_.report_.as_ref() else {
        return Err("--async 需要 --report".into());
    };
    let contract_ = match &options_.contract_ {
        Some(path) => Some(report_contract_(&load_contract_(
            Some(path),
            A::clone(alloc_),
        )?)),
        None => None,
    };
    let request = AnalysisJobRequest_ {
        revision_: options_.rev_.clone(),
        params_: params_report_(params_, alloc_),
        contract_,
    };
    let body = encode_json_(&request, OptionRepr::Null)?;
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
    let submitted: JobStatusResponse_<A> = decode_json_(
        &response.body,
        OptionRepr::Null,
        UnknownPolicy::Skip,
        A::clone(alloc_),
    )
    .map_err(|error| format!("解析分析任务响应失败：{error}"))?;
    if submitted.job_id_.is_empty() {
        return Err("分析任务响应缺少 job_id".into());
    }
    let job_id = submitted.job_id_.clone();
    eprintln!("cqb_navi: 已提交分析任务 {job_id}");
    let mut current = submitted;
    loop {
        match current.status_.as_str() {
            "succeeded" => break,
            "failed" | "cancelled" => {
                let message = current.error_.as_deref().unwrap_or("分析任务未成功");
                return Err(format!(
                    "分析任务 {job_id} 状态 {}：{message}",
                    current.status_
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
                current = decode_json_(
                    &response.body,
                    OptionRepr::Null,
                    UnknownPolicy::Skip,
                    A::clone(alloc_),
                )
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
        "cqb_navi: 分析任务 {job_id} 完成，已写入 {}",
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

    /// 测试目标：异步分析请求保持 null 信封字段，状态响应可跳过未知字段。
    /// Test goal: the async analysis request keeps null envelope fields and the status
    /// response skips unknown fields.
    ///
    /// - 手段：用静态请求类型编码默认参数请求并解析，再解码带未知字段的任务状态。
    /// - 判定：revision/contract 为 null、params 含 cluster；状态字段正确且未知字段被跳过。
    /// - Method: encode a default-parameter request with the static request type and parse
    ///   it, then decode a job status containing an unknown field.
    /// - Verdict: revision/contract are null and params has cluster; status fields are
    ///   correct and the unknown field is skipped.
    #[test]
    fn analysis_request_and_status_are_static_() {
        let request = AnalysisJobRequest_ {
            revision_: None,
            params_: params_report_(&AnalysisParams_::default(), &Global),
            contract_: None,
        };
        let bytes = encode_json_(&request, OptionRepr::Null)
            .expect("请求应可编码");
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).expect("请求应为合法 JSON");
        assert!(value["revision"].is_null());
        assert!(value["contract"].is_null());
        assert_eq!(value["params"]["cluster"], "scc");
        let status: JobStatusResponse_ = decode_json_(
            br#"{"job_id":"j","status":"running","error":null,"extra":1}"#,
            OptionRepr::Null,
            UnknownPolicy::Skip,
            Global,
        )
        .expect("状态响应应可解码");
        assert_eq!(status.job_id_.as_str(), "j");
        assert_eq!(status.status_.as_str(), "running");
        assert_eq!(status.error_, None);
    }
}

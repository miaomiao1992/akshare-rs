//! 验证东方财富 clist 分页机制：stock_zh_a_spot_em_paged()。
//!
//! 用 wiremock 按 pn 查询参数返回不同页的数据，覆盖：
//! - 单页 / 多页合并
//! - total 驱动的页数计算
//! - limit 截断
//! - 单页失败时保留已取数据
//! - 按代码去重
//! - 返回 total 为 0 时退化为单页

mod common;

use wiremock::matchers::{method, path_regex, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// 生成 n 条东方财富 spot 行，代码从 start 开始递增
fn rows(start: u32, n: u32) -> Vec<serde_json::Value> {
    (0..n)
        .map(|i| {
            let code = format!("{:06}", start + i);
            serde_json::json!({
                "f2": 10.5,
                "f3": 1.5,
                "f12": code,
                "f14": format!("股票{code}"),
            })
        })
        .collect()
}

/// 挂载指定页码的 clist mock
async fn mount_page(server: &MockServer, pn: usize, total: usize, page_rows: Vec<serde_json::Value>) {
    let pn_str = pn.to_string();
    Mock::given(method("GET"))
        .and(path_regex("/api/qt/clist/get"))
        .and(query_param("pn", pn_str.as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "rc": 0,
            "data": { "total": total, "diff": page_rows },
        })))
        .mount(server)
        .await;
}

/// 挂载一个按 pn 分发的 clist mock；page_rows 为每一页的行集合
async fn mount_paged(server: &MockServer, total: usize, pages: Vec<Vec<serde_json::Value>>) {
    for (idx, page_rows) in pages.into_iter().enumerate() {
        mount_page(server, idx + 1, total, page_rows).await;
    }
}

#[tokio::test]
async fn test_single_page() {
    let server = MockServer::start().await;
    mount_paged(&server, 3, vec![rows(1, 3)]).await;
    let client = common::mock_client(&server);

    let result = client.stock_zh_a_spot_em_paged(100).await.unwrap();
    assert_eq!(result.len(), 3, "单页应返回全部 3 条");
    assert_eq!(result[0].code, "000001");
    assert_eq!(result[2].code, "000003");
}

#[tokio::test]
async fn test_multi_page_merge() {
    let server = MockServer::start().await;
    // total=250，每页 100 条，共 3 页
    mount_paged(
        &server,
        250,
        vec![rows(1, 100), rows(101, 100), rows(201, 50)],
    )
    .await;
    let client = common::mock_client(&server);

    let result = client.stock_zh_a_spot_em_paged(1000).await.unwrap();
    assert_eq!(result.len(), 250, "应合并三页共 250 条");
    assert_eq!(result[0].code, "000001");
    assert_eq!(result[249].code, "000250");
    // 按代码升序
    assert!(result.windows(2).all(|w| w[0].code <= w[1].code));
}

#[tokio::test]
async fn test_limit_truncation() {
    let server = MockServer::start().await;
    mount_paged(
        &server,
        250,
        vec![rows(1, 100), rows(101, 100), rows(201, 50)],
    )
    .await;
    let client = common::mock_client(&server);

    let result = client.stock_zh_a_spot_em_paged(120).await.unwrap();
    assert_eq!(result.len(), 120, "limit=120 时应截断到 120 条");
    assert_eq!(result[119].code, "000120");
}

#[tokio::test]
async fn test_limit_zero() {
    let server = MockServer::start().await;
    mount_paged(&server, 250, vec![rows(1, 100)]).await;
    let client = common::mock_client(&server);

    let result = client.stock_zh_a_spot_em_paged(0).await.unwrap();
    assert!(result.is_empty(), "limit=0 应返回空且不发请求");
}

#[tokio::test]
async fn test_total_zero_falls_back_to_single_page() {
    let server = MockServer::start().await;
    // total=0 时只取第一页
    mount_paged(&server, 0, vec![rows(1, 5)]).await;
    let client = common::mock_client(&server);

    let result = client.stock_zh_a_spot_em_paged(1000).await.unwrap();
    assert_eq!(result.len(), 5, "total=0 时应退化为单页");
}

#[tokio::test]
async fn test_page_failure_keeps_partial_data() {
    let server = MockServer::start().await;
    // 第一页正常，第二页返回 500，第三页正常
    mount_page(&server, 1, 250, rows(1, 100)).await;
    Mock::given(method("GET"))
        .and(path_regex("/api/qt/clist/get"))
        .and(query_param("pn", "2"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    mount_page(&server, 3, 250, rows(201, 50)).await;
    let client = common::mock_client(&server);

    let result = client.stock_zh_a_spot_em_paged(1000).await.unwrap();
    assert_eq!(result.len(), 150, "第二页失败时应保留第一、三页共 150 条");
    assert!(result.iter().any(|q| q.code == "000001"));
    assert!(result.iter().any(|q| q.code == "000250"));
    assert!(!result.iter().any(|q| q.code == "000101"));
}

#[tokio::test]
async fn test_dedup_by_code() {
    let server = MockServer::start().await;
    // 两页返回重复代码，应去重
    mount_paged(&server, 200, vec![rows(1, 100), rows(1, 100)]).await;
    let client = common::mock_client(&server);

    let result = client.stock_zh_a_spot_em_paged(1000).await.unwrap();
    assert_eq!(result.len(), 100, "重复代码应去重到 100 条");
    assert!(result.windows(2).all(|w| w[0].code < w[1].code));
}

#[tokio::test]
async fn test_legacy_single_page_still_works() {
    let server = MockServer::start().await;
    mount_paged(&server, 3, vec![rows(1, 3)]).await;
    let client = common::mock_client(&server);

    // 原接口保持不变：只取第一页
    let result = client.stock_zh_a_spot_em().await.unwrap();
    assert_eq!(result.len(), 3);
}

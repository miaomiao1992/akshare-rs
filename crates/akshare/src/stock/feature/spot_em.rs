//! Spot market data from Eastmoney (stock_zh_a_spot_em, stock_sh_a_spot, etc.)

use super::helpers::json_f64;
use super::types::SpotQuote;
use crate::client::AkShareClient;
use crate::error::Result;

const SPOT_FIELDS: &str =
    "f2,f3,f4,f5,f6,f7,f8,f9,f10,f12,f13,f14,f15,f16,f17,f18,f20,f21,f23,f24,f25,f22,f11,f62";

fn parse_spot_quote(v: &serde_json::Value) -> Option<SpotQuote> {
    let code = v.get("f12")?.as_str()?.to_string();
    let name = v.get("f14")?.as_str()?.to_string();
    Some(SpotQuote {
        code,
        name,
        latest_price: json_f64(v, "f2"),
        change_pct: json_f64(v, "f3"),
        change_amount: json_f64(v, "f4"),
        volume: json_f64(v, "f5"),
        amount: json_f64(v, "f6"),
        amplitude_pct: json_f64(v, "f7"),
        turnover_rate: json_f64(v, "f8"),
        pe_dynamic: json_f64(v, "f9"),
        volume_ratio: json_f64(v, "f10"),
        high: json_f64(v, "f15"),
        low: json_f64(v, "f16"),
        open: json_f64(v, "f17"),
        prev_close: json_f64(v, "f18"),
        total_market_cap: json_f64(v, "f20"),
        circulating_market_cap: json_f64(v, "f21"),
        speed: json_f64(v, "f22"),
        pb: json_f64(v, "f23"),
        change_60d: json_f64(v, "f24"),
        change_ytd: json_f64(v, "f25"),
        change_5min: json_f64(v, "f62"),
    })
}

impl AkShareClient {
    /// 东方财富网-沪深京 A 股-实时行情（分页拉取全市场）
    ///
    /// 东方财富 clist 接口单页最多返回 100 条（即使 pz=5000 也只回第一页），
    /// 本方法按 `pn` 逐页拉取，直到取满 `total` 或达到 `limit`，返回最多 `limit` 条。
    /// 单页失败不影响整体：已取到的数据会保留，避免个别页抖动导致全部失败。
    pub async fn stock_zh_a_spot_em_paged(&self, limit: usize) -> Result<Vec<SpotQuote>> {
        const FS: &str = "m:0 t:6,m:0 t:80,m:1 t:2,m:1 t:23,m:0 t:81 s:2048";
        const PAGE_SIZE: usize = 100;

        if limit == 0 {
            return Ok(Vec::new());
        }

        let first = self
            .clist_spot_fetch_page(1, FS, SPOT_FIELDS, PAGE_SIZE, "f12")
            .await;

        let (mut rows, total) = match first {
            Ok(v) => v,
            Err(_) => {
                // 东方财富不可用（限流/网络）时退回新浪全市场数据源
                return self.stock_zh_a_spot_em_paged_sina(limit).await;
            }
        };

        let page_count = if total > 0 {
            ((total + PAGE_SIZE - 1) / PAGE_SIZE).min(200)
        } else {
            1
        };
        let needed = ((limit + PAGE_SIZE - 1) / PAGE_SIZE).min(page_count);

        for pn in 2..=needed {
            if let Ok((mut page_rows, _)) = self
                .clist_spot_fetch_page(pn, FS, SPOT_FIELDS, PAGE_SIZE, "f12")
                .await
            {
                rows.append(&mut page_rows);
            }
        }

        let mut quotes: Vec<SpotQuote> = rows.iter().filter_map(parse_spot_quote).collect();
        quotes.sort_by(|a, b| a.code.cmp(&b.code));
        quotes.dedup_by(|a, b| a.code == b.code);
        quotes.truncate(limit);
        Ok(quotes)
    }

    /// 新浪数据源的分页兜底：Market_Center.getHQNodeStockCount 拿总数，
    /// 再逐页 getHQNodeData 拉取（每页 80 条），映射到统一的 SpotQuote。
    async fn stock_zh_a_spot_em_paged_sina(&self, limit: usize) -> Result<Vec<SpotQuote>> {
        const PAGE_SIZE: usize = 80;
        let count_url = "https://vip.stock.finance.sina.com.cn/quotes_service/api/json_v2.php/Market_Center.getHQNodeStockCount";
        let count_resp = crate::util::send_and_check(self.get(count_url).query(&[("node", "hs_a")])).await?;
        let count_text = count_resp.text().await.map_err(crate::error::Error::from)?;
        let total: usize = count_text
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(0);

        let list_url = "https://vip.stock.finance.sina.com.cn/quotes_service/api/json_v2.php/Market_Center.getHQNodeData";
        let page_count = ((total + PAGE_SIZE - 1) / PAGE_SIZE).min(200);
        let needed = ((limit + PAGE_SIZE - 1) / PAGE_SIZE).min(page_count);

        let mut quotes: Vec<SpotQuote> = Vec::new();
        for page in 1..=needed {
            let page_str = page.to_string();
            let num_str = PAGE_SIZE.to_string();
            let resp = crate::util::send_and_check(self.get(list_url).query(&[
                ("page", page_str.as_str()),
                ("num", num_str.as_str()),
                ("sort", "symbol"),
                ("asc", "1"),
                ("node", "hs_a"),
            ]))
            .await?;
            let data: Vec<serde_json::Value> = resp.json().await.map_err(crate::error::Error::from)?;
            for v in &data {
                let code = v.get("code").and_then(|x| x.as_str()).unwrap_or("");
                if code.is_empty() {
                    continue;
                }
                quotes.push(SpotQuote {
                    code: code.to_string(),
                    name: v.get("name").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                    latest_price: json_f64(v, "trade"),
                    change_pct: json_f64(v, "changepercent"),
                    change_amount: json_f64(v, "pricechange"),
                    volume: json_f64(v, "volume"),
                    amount: json_f64(v, "amount"),
                    turnover_rate: json_f64(v, "turnoverratio"),
                    pe_dynamic: json_f64(v, "per"),
                    volume_ratio: 0.0,
                    high: json_f64(v, "high"),
                    low: json_f64(v, "low"),
                    open: json_f64(v, "open"),
                    prev_close: json_f64(v, "settlement"),
                    total_market_cap: json_f64(v, "mktcap"),
                    circulating_market_cap: json_f64(v, "nmc"),
                    pb: json_f64(v, "pb"),
                    amplitude_pct: 0.0,
                    speed: 0.0,
                    change_60d: 0.0,
                    change_ytd: 0.0,
                    change_5min: 0.0,
                });
            }
        }
        quotes.sort_by(|a, b| a.code.cmp(&b.code));
        quotes.dedup_by(|a, b| a.code == b.code);
        quotes.truncate(limit);
        if quotes.is_empty() {
            return Err(crate::error::Error::not_found("sina returned no A-share spot data"));
        }
        Ok(quotes)
    }

    /// 东方财富网-沪深京 A 股-实时行情
    pub async fn stock_zh_a_spot_em(&self) -> Result<Vec<SpotQuote>> {
        let items = self
            .clist_spot_fetch(
                "m:0 t:6,m:0 t:80,m:1 t:2,m:1 t:23,m:0 t:81 s:2048",
                SPOT_FIELDS,
                "5000",
                "f12",
            )
            .await?;
        Ok(items.iter().filter_map(parse_spot_quote).collect())
    }

    /// 东方财富网-沪 A 股-实时行情
    pub async fn stock_sh_a_spot(&self) -> Result<Vec<SpotQuote>> {
        let items = self
            .clist_spot_fetch("m:1 t:2,m:1 t:23", SPOT_FIELDS, "5000", "f12")
            .await?;
        Ok(items.iter().filter_map(parse_spot_quote).collect())
    }

    /// 东方财富网-深 A 股-实时行情
    pub async fn stock_sz_a_spot(&self) -> Result<Vec<SpotQuote>> {
        let items = self
            .clist_spot_fetch("m:0 t:6,m:0 t:80", SPOT_FIELDS, "5000", "f12")
            .await?;
        Ok(items.iter().filter_map(parse_spot_quote).collect())
    }

    /// 东方财富网-京 A 股-实时行情
    pub async fn stock_bj_a_spot(&self) -> Result<Vec<SpotQuote>> {
        let items = self
            .clist_spot_fetch("m:0 t:81 s:2048", SPOT_FIELDS, "5000", "f12")
            .await?;
        Ok(items.iter().filter_map(parse_spot_quote).collect())
    }

    /// 东方财富网-新股-实时行情
    pub async fn stock_new_a_spot(&self) -> Result<Vec<SpotQuote>> {
        let items = self
            .clist_spot_fetch("m:0 f:8,m:1 f:8", SPOT_FIELDS, "5000", "f26")
            .await?;
        Ok(items.iter().filter_map(parse_spot_quote).collect())
    }

    /// 东方财富网-创业板-实时行情
    pub async fn stock_cy_a_spot(&self) -> Result<Vec<SpotQuote>> {
        let items = self
            .clist_spot_fetch("m:0 t:80", SPOT_FIELDS, "5000", "f12")
            .await?;
        Ok(items.iter().filter_map(parse_spot_quote).collect())
    }

    /// 东方财富网-科创板-实时行情
    pub async fn stock_kc_a_spot(&self) -> Result<Vec<SpotQuote>> {
        let items = self
            .clist_spot_fetch("m:1 t:23", SPOT_FIELDS, "5000", "f12")
            .await?;
        Ok(items.iter().filter_map(parse_spot_quote).collect())
    }

    /// 东方财富网-AB 股比价
    pub async fn stock_zh_ab_comparison(&self) -> Result<Vec<SpotQuote>> {
        let items = self
            .clist_spot_fetch("m:0 t:6,m:0 t:80,m:1 t:2", SPOT_FIELDS, "5000", "f12")
            .await?;
        Ok(items.iter().filter_map(parse_spot_quote).collect())
    }

    /// 东方财富网-B 股-实时行情
    pub async fn stock_zh_b_spot_em(&self) -> Result<Vec<SpotQuote>> {
        let items = self
            .clist_spot_fetch("m:0 t:7,m:1 t:3", SPOT_FIELDS, "5000", "f12")
            .await?;
        Ok(items.iter().filter_map(parse_spot_quote).collect())
    }

    /// 东方财富网-港股-实时行情
    pub async fn stock_hk_spot_em(&self) -> Result<Vec<SpotQuote>> {
        let items = self
            .clist_spot_fetch("m:128 t:3,m:128 t:4", SPOT_FIELDS, "5000", "f12")
            .await?;
        Ok(items.iter().filter_map(parse_spot_quote).collect())
    }

    /// 东方财富网-港股主板-实时行情
    pub async fn stock_hk_main_board_spot(&self) -> Result<Vec<SpotQuote>> {
        let items = self
            .clist_spot_fetch("m:128 t:3", SPOT_FIELDS, "5000", "f12")
            .await?;
        Ok(items.iter().filter_map(parse_spot_quote).collect())
    }

    /// 东方财富网-美股-实时行情
    pub async fn stock_us_spot_em(&self) -> Result<Vec<SpotQuote>> {
        let items = self
            .clist_spot_fetch("m:105,m:106", SPOT_FIELDS, "5000", "f12")
            .await?;
        Ok(items.iter().filter_map(parse_spot_quote).collect())
    }
}

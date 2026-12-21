//! 仅用内存中的预设响应验证真实请求，测试编译时不包含对游戏服务器的发送逻辑。
use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;

struct Script {
    replies: VecDeque<(&'static str, u16, V)>,
    requests: Vec<reqwest::Request>,
}
tokio::task_local! {static SCRIPT:RefCell<Script>;}
pub(super) fn reply(req: reqwest::Request) -> R<(u16, V)> {
    SCRIPT.with(|data| {
        let mut fixture = data.borrow_mut();
        let (path, status, v) = fixture.replies.pop_front().expect("出现了额外的请求");
        assert_eq!(req.url().path(), path);
        fixture.requests.push(req);
        Ok((status, v))
    })
}
async fn play(
    g: &str,
    c: V,
    replies: Vec<(&'static str, u16, V)>,
) -> (V, V, Vec<reqwest::Request>) {
    let fixture = Script {
        requests: vec![],
        replies: replies.into(),
    };
    SCRIPT
        .scope(RefCell::new(fixture), async {
            let (r, u) = signin(&Client::new(), &json!({"game":g,"credentials":c})).await;
            SCRIPT.with(|data| {
                let mut fixture = data.borrow_mut();
                assert!(fixture.replies.is_empty(), "还有未请求的接口");
                (r, u, std::mem::take(&mut fixture.requests))
            })
        })
        .await
}
#[tokio::test]
async fn kuro_web_role_and_reward() {
    let day = chrono::Utc::now().format("%F").to_string();
    let (r, u, q) = play(
        "kuro",
        json!({"source":"web","token":"demo","distinct_id":"d","devcode":"device"}),
        vec![
            (
                "/user/mineV2",
                200,
                json!({"code":200,"data":{"mine":{"userId":4}}}),
            ),
            (
                "/user/role/findRoleList",
                200,
                json!({"code":200,"data":[{"roleId":5,"roleName":"风"}]}),
            ),
            ("/encourage/signIn/v2", 200, json!({"code":1511})),
            (
                "/encourage/signIn/queryRecordV2",
                200,
                json!({"code":200,"data":[{"sigInDate":day,"goodsName":"石","goodsNum":2}]}),
            ),
        ],
    )
    .await;
    assert_eq!(q[0].headers()["source"], "h5");
    assert_eq!(q[2].headers()["source"], "h5");
    assert_eq!(u, json!({"userId":"4","roleId":"5","roleName":"风"}));
    assert_eq!(r["reward"], "石 ×2");
    assert_eq!(r["status"], "already");
}
#[tokio::test]
async fn tajiduo_402_without_refresh_clear_error() {
    let (r, _u, _q) = play(
        "tajiduo",
        json!({"token":"bad","refreshToken":"","deviceid":"D","uid":"0"}),
        vec![
            ("/apihub/api/signin", 402, json!({"ok":false,"code":402})),
            (
                "/apihub/api/getUserTasks",
                402,
                json!({"ok":false,"code":402}),
            ),
        ],
    )
    .await;
    assert_eq!(r["status"], "auth-expired");
    assert_eq!(r["title"], "❌ 登录凭据已失效，请重新登录");
    assert_eq!(r["ok"], false);
}
#[tokio::test]
async fn mihoyo_renew_before_sign() {
    let (r,u,q)=play("mihoyo",json!({"stokenV2":"example","mid":"id","cookie":"cookie_token=old; account_id=7","gameUid":"1","region":"demo"}),vec![
 ("/account/auth/api/getCookieAccountInfoBySToken",200,json!({"retcode":0,"data":{"cookie_token":"changed"}})),
 ("/event/luna/home",200,json!({"data":{"awards":[{"name":"星","cnt":2}]}})),
 ("/event/luna/info",200,json!({"data":{"is_sign":false}})),
 ("/event/luna/sign",200,json!({"retcode":0})),
 ("/event/luna/info",200,json!({"data":{"is_sign":true,"total_sign_day":1}})),
 ]).await;
    assert_eq!(q[0].headers()["cookie"], "stoken_v2=example; mid=id");
    assert_eq!(q[3].headers()["cookie"], s(&u["cookie"]));
    assert_eq!(u["cookie"], "cookie_token=changed; account_id=7");
    assert_eq!(r["reward"], "星 ×2");
    assert_eq!(r["ok"], true);
}
const SIGN: &str = "/apihub/api/signin";
const CARDS: &str = "/apihub/api/getGameRecordCard";
const STATE: &str = "/apihub/awapi/signin/state";
const GAME: &str = "/apihub/awapi/sign";
fn creds() -> V {
    json!({"token":"old","refreshToken":"refresh","uid":"1","deviceid":"d"})
}
fn success(d: V) -> V {
    json!({"code":0,"ok":true,"data":d})
}
#[tokio::test]
async fn tajiduo_all_roles_without_renewal() {
    let cards = json!([
    {"gameId":1,"bindRoleInfo":{"roleId":"a","roleName":"甲"}},
    {"gameId":2,"bindRoleInfo":{"roleId":"b","roleName":"乙"}},
    {"gameId":3,"bindRoleInfo":{}}
    ]);
    let (r, u, q) = play(
        "tajiduo",
        creds(),
        vec![
            (SIGN, 200, success(json!({"goldCoin":1}))),
            (CARDS, 200, success(cards)),
            (STATE, 200, success(json!({"todaySign":false}))),
            (GAME, 200, success(json!({}))),
            (STATE, 200, success(json!({"days":1}))),
            (
                "/apihub/awapi/sign/rewards",
                200,
                success(json!({"rewards":[{"name":"币","num":2}]})),
            ),
            (STATE, 200, success(json!({"todaySign":false}))),
            (GAME, 200, json!({"code":5052})),
        ],
    )
    .await;
    assert_eq!(q[0].body().unwrap().as_bytes().unwrap(), b"communityId=2");
    assert_eq!(
        q[3].body().unwrap().as_bytes().unwrap(),
        b"gameId=1&roleId=a"
    );
    assert_eq!(
        q[7].body().unwrap().as_bytes().unwrap(),
        b"gameId=2&roleId=b"
    );
    assert!(q.iter().all(|r| r.headers()["authorization"] == "old"));
    assert_eq!(u, json!({}));
    assert_eq!(r["ok"], true);
    assert_eq!(r["roleName"], "甲");
    assert_eq!(r["reward"], "币 ×2");
}
#[tokio::test]
async fn tajiduo_retry_once() {
    for (status, code) in [(401, 0), (200, 402)] {
        let (r, u, q) = play(
            "tajiduo",
            creds(),
            vec![
                (SIGN, status, json!({"code":code})),
                (
                    "/usercenter/api/refreshToken",
                    200,
                    success(json!({"accessToken":"new","refreshToken":"updated","uid":2})),
                ),
                (SIGN, 200, json!({"code":5001})),
                (CARDS, 401, json!({"code":401})),
            ],
        )
        .await;
        assert_eq!(q[0].headers()["authorization"], "old");
        assert_eq!(q[1].headers()["authorization"], "refresh");
        assert_eq!(q[2].headers()["authorization"], "new");
        assert_eq!(u, json!({"token":"new","refreshToken":"updated","uid":"2"}));
        assert_eq!(r["ok"], false)
    }
}
#[tokio::test]
async fn tajiduo_sms_form_and_login() {
    let fp = tajiduo::generate();
    let script = Script {
        requests: vec![],
        replies: vec![
            (
                "/openApi/sms/new/login",
                200,
                json!({"code":0,"result":{"token":"demo","userId":1}}),
            ),
            (
                "/usercenter/api/login",
                200,
                success(json!({"accessToken":"sample","uid":2})),
            ),
        ]
        .into(),
    };
    SCRIPT
        .scope(RefCell::new(script), async {
            let c = tajiduo::sms(&Client::new(), "sample", "1234", &fp)
                .await
                .unwrap();
            assert_eq!(c["uid"], "2");
            assert_eq!(c["deviceid"], fp["deviceid"]);
            SCRIPT.with(|data| {
                let q = &data.borrow().requests;
                let body = q[0].body().unwrap().as_bytes().unwrap();
                let form: std::collections::BTreeMap<_, _> =
                    url::form_urlencoded::parse(body).collect();
                assert_eq!(form["captcha"], "MsojN9nfjZRfVMQdGXpJrw==");
                assert_eq!(form["sign"].len(), 32);
                assert_eq!(q[1].headers()["deviceid"], s(&fp["deviceid"]));
            })
        })
        .await
}

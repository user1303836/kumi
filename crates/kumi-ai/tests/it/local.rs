//! Stream normalization for local models.

use futures::{stream, StreamExt};
use kumi_ai::{
    http::{ByteStream, Response},
    providers::compat::{mend_stream, think_splitter},
};
use serde_json::{json, Value};
fn delta(value: Value, finish: Option<&str>) -> Value {
    json!({"object":"chat.completion.chunk","choices":[{"index":0,"delta":value,"finish_reason":finish}]})
}
#[test]
fn thinking_written_into_the_words_is_split_out_only_when_the_answer_opens_with_it_wherever_the_tags_fall() {
    fn split(chunks: &[&str]) -> [String; 2] {
        let mut splitter = think_splitter();
        let mut output = [String::new(), String::new()];
        for chunk in chunks {
            let split = splitter.push(chunk);
            output[0] += &split.reasoning;
            output[1] += &split.text;
        }
        let split = splitter.flush();
        output[0] += &split.reasoning;
        output[1] += &split.text;
        output
    }
    assert_eq!(split(&["<think>Hmm.</think>\n\nAnswer."]), ["Hmm.", "Answer."]);
    assert_eq!(split(&["  <th", "ink>Hm", "m.</thi", "nk>", "\n", "Answer."]), ["Hmm.", "Answer."]);
    assert_eq!(split(&["Use <think> tags like this."]), ["", "Use <think> tags like this."]);
    assert_eq!(split(&["<b>Bold</b>"]), ["", "<b>Bold</b>"]);
    assert_eq!(split(&["<think>Still thinking"]), ["Still thinking", ""]);
}
async fn mend(events: &str) -> Vec<Value> {
    let body: ByteStream = Box::pin(stream::iter(events.as_bytes().chunks(3).map(|chunk| Ok(chunk.to_vec())).collect::<Vec<_>>()));
    let mut response = Response::text_response(200, "");
    response.body = Some(mend_stream(body));
    response
        .text()
        .await
        .unwrap()
        .lines()
        .filter(|line| line.starts_with("data: ") && *line != "data: [DONE]")
        .map(|line| serde_json::from_str(&line[6..]).unwrap())
        .collect()
}
#[tokio::test]
async fn a_mended_stream_gives_each_call_one_id_its_arguments_as_text_and_a_finish_without_touching_a_stream_that_needs_none() {
    let events = [
        delta(json!({"tool_calls":[{"index":0,"id":"","function":{"name":"get_tempo","arguments":""}}]}), None),
        delta(json!({"tool_calls":[{"index":0,"function":{"arguments":"{\"precise\":"}}]}), None),
        delta(json!({"tool_calls":[{"index":0,"function":{"arguments":"true}"}}]}), None),
        delta(json!({"tool_calls":[{"function":{"name":"play","arguments":{}}}]}), None),
    ]
    .iter()
    .map(|chunk| format!("data: {chunk}\n\n"))
    .collect::<String>()
        + "data: [DONE]\n\n";
    let chunks = mend(&events).await;
    let ids: Vec<_> = chunks[..3].iter().map(|chunk| chunk["choices"][0]["delta"]["tool_calls"][0]["id"].as_str().unwrap()).collect();
    assert!(ids.iter().all(|id| *id == ids[0]));
    assert!(ids[0].starts_with("call_"));
    let second = &chunks[3]["choices"][0]["delta"]["tool_calls"][0];
    assert_eq!(second["index"], json!(1));
    assert_ne!(second["id"], ids[0]);
    assert_eq!(second["function"]["arguments"], "{}");
    assert_eq!(chunks.last().unwrap()["choices"][0]["finish_reason"], "tool_calls");
    // A server can start numbering at one and leave later calls unnumbered.
    let events = [
        delta(json!({"tool_calls":[{"index":1,"id":"one","function":{"name":"read","arguments":"{}"}}]}), None),
        delta(json!({"tool_calls":[{"id":"two","function":{"name":"check","arguments":"{"}}]}), None),
        delta(json!({"tool_calls":[{"id":"two","function":{"arguments":"}"}}]}), None),
        // An explicit index can still arrive after the corresponding number was synthesized.
        delta(json!({"tool_calls":[{"index":2,"id":"three","function":{"name":"look","arguments":"{"}}]}), None),
        delta(json!({"tool_calls":[{"id":"four","function":{"arguments":"{"}}]}), None),
        delta(json!({"tool_calls":[{"index":2,"function":{"arguments":"}"}}]}), None),
        delta(json!({"tool_calls":[{"id":"four","function":{"name":"list","arguments":"}"}}]}), None),
        delta(json!({"tool_calls":[{"id":"one","function":{"arguments":" "}}]}), None),
    ]
    .iter()
    .map(|chunk| format!("data: {chunk}\n\n"))
    .collect::<String>()
        + "data: [DONE]\n\n";
    let chunks = mend(&events).await;
    let calls: Vec<_> = chunks[..8].iter().map(|c| &c["choices"][0]["delta"]["tool_calls"][0]).collect();
    assert_ne!(calls[0]["index"], calls[1]["index"], "{calls:?}");
    assert_eq!(calls[1]["index"], calls[2]["index"]);
    assert_eq!(calls[1]["id"], "two");
    assert_eq!(calls[2]["id"], "two");
    for (i, id) in ["one", "two", "two", "three", "four", "three", "four", "one"].iter().enumerate() {
        assert_eq!(calls[i]["id"], *id, "{calls:?}");
        for prior in &calls[..i] {
            assert_eq!(prior["id"] == *id, prior["index"] == calls[i]["index"], "{calls:?}");
        }
    }
    // Some servers omit the index on the first fragment, then send only an
    // index. A function name can also arrive separately from its id.
    let events = [
        json!({"id":"first","function":{"name":"look","arguments":"{"}}),
        json!({"index":0,"function":{"arguments":"}"}}),
        json!({"id":"second","function":{"arguments":"{"}}),
        json!({"function":{"name":"check","arguments":"}"}}),
        json!({"index":9.0,"function":{"name":"look","arguments":"{"}}),
        json!({"index":9.0,"id":"late","function":{"arguments":" "}}),
        json!({"id":"late","function":{"arguments":"}"}}),
        json!({"id":"third","function":{"arguments":"{"}}),
        json!({"index":3,"function":{"name":"read","arguments":"}"}}),
        json!({"function":{"name":"list","arguments":"{"}}),
        json!({"index":4,"id":"fourth","function":{"arguments":"}"}}),
        json!({"id":"fourth","function":{"arguments":" "}}),
    ]
    .iter()
    .map(|call| format!("data: {}\n\n", delta(json!({"tool_calls":[call]}), None)))
    .collect::<String>();
    let chunks = mend(&events).await;
    let calls: Vec<_> = chunks[..12].iter().map(|c| &c["choices"][0]["delta"]["tool_calls"][0]).collect();
    for (start, end) in [(0, 1), (2, 3), (4, 5), (4, 6), (7, 8), (9, 10), (9, 11)] {
        assert_eq!(calls[start]["index"], calls[end]["index"], "{calls:?}");
        assert_eq!(calls[start]["id"], calls[end]["id"], "{calls:?}");
    }
    let plain = [delta(json!({"content":"Hi."}), None), delta(json!({}), Some("stop"))]
        .iter()
        .map(|chunk| format!("data: {chunk}\n\n"))
        .collect::<String>()
        + "data: [DONE]\n\n";
    assert_eq!(mend(&plain).await, [delta(json!({"content":"Hi."}), None), delta(json!({}), Some("stop"))]);
}
#[test]
fn a_local_done_finishes_with_cr_only_or_split_crlf_while_the_body_is_still_open() {
    use futures::FutureExt;
    for ending in ["\r", "\r\n", "\n"] {
        let content = delta(json!({"content":"hello"}), None);
        let events = format!("data: {content}{ending}{ending}data: [DONE]{ending}{ending}");
        let body = stream::iter(events.into_bytes().into_iter().map(|b| Ok(vec![b]))).chain(stream::pending());
        let parts = mend_stream(Box::pin(body))
            .collect::<Vec<_>>()
            .now_or_never()
            .unwrap_or_else(|| panic!("still reading after [DONE] with {ending:?}"));
        let bytes = parts.into_iter().collect::<Result<Vec<_>, _>>().unwrap().concat();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("hello") && text.contains(r#""finish_reason":"stop""#) && text.ends_with("data: [DONE]\n\n"), "{text}");
    }
}
#[tokio::test]
async fn mended_streams_preserve_utf8_and_thinking_across_byte_boundaries() {
    let events = [delta(json!({"content":"<think>想</think>\n答🌱"}), None), delta(json!({}), Some("stop"))]
        .iter()
        .map(|chunk| format!("data: {chunk}\n\n"))
        .collect::<String>();
    let output = mend(&events).await;
    assert_eq!(output[0]["choices"][0]["delta"]["reasoning_content"], "想");
    assert_eq!(output[0]["choices"][0]["delta"]["content"], "答🌱");
    let body = Box::pin(stream::iter([Err(kumi_ai::error::LanguageModelError::other("disconnected"))]));
    let output: Vec<_> = mend_stream(body).collect().await;
    assert_eq!(output.len(), 1);
    assert!(output[0].is_err());
}

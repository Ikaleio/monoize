package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"github.com/gorilla/websocket"
	"io"
	"maps"
	"net/http"
	"os"
	"strings"
	"sync"
	"sync/atomic"
	"time"
)

type Obj = map[string]any

var mu sync.Mutex
var counts = map[string]int{}
var seq atomic.Int64

func add(k string, n int) { mu.Lock(); counts[k] += n; mu.Unlock() }
func notePeak(k string, n int) {
	mu.Lock()
	if counts[k] < n {
		counts[k] = n
	}
	mu.Unlock()
}

var chunks = max(1, atoi(os.Getenv("REPLAY_CHUNKS")))
var pace = time.Millisecond * time.Duration(atoi(os.Getenv("REPLAY_INTERVAL_MS")))

func events(n int64, thread string, cleanup bool, arrival int64) []Obj {
	id := fmt.Sprintf("resp_%s_%d_%d_%d", thread, n, arrival, time.Now().UnixMicro())
	model := "gpt-5.4"
	inputN, outputN := 12345, 0
	out := []Obj{}
	frames := []Obj{{"type": "response.created", "sequence_number": 0, "response": Obj{"id": id, "object": "response", "model": model, "status": "in_progress", "output": []Obj{}}}}
	if cleanup || chunks > 1 {
		text := thread + ": " + strings.Repeat("read current tool output and continue. ", 16)
		outputN = 112
		if cleanup {
			inputN = 30000
			outputN = 2000
			text = thread + ": " + answer
		}
		msg := fmt.Sprintf("msg_%d", n)
		item := Obj{"type": "message", "role": "assistant", "id": msg, "status": "completed", "content": []Obj{{"type": "output_text", "text": text, "annotations": []any{}}}}
		out = append(out, item)
		frames = append(frames, Obj{"type": "response.output_item.added", "sequence_number": 1, "output_index": 0, "item": Obj{"type": "message", "role": "assistant", "id": msg, "status": "in_progress", "content": []Obj{}}})
		at := func(kind string, rest Obj) Obj {
			event := Obj{"type": "response." + kind, "sequence_number": len(frames), "item_id": msg, "output_index": 0, "content_index": 0}
			maps.Copy(event, rest)
			return event
		}
		// A gateway that waits for output before it answers recognizes the output by this event.
		frames = append(frames, at("content_part.added", Obj{"part": Obj{"type": "output_text", "text": "", "annotations": []any{}}}))
		runes := []rune(text)
		for j := 0; j < chunks; j++ {
			part := string(runes[j*len(runes)/chunks : (j+1)*len(runes)/chunks])
			frames = append(frames, at("output_text.delta", Obj{"delta": part}))
		}
		frames = append(frames, at("output_text.done", Obj{"text": text}))
		frames = append(frames, at("content_part.done", Obj{"part": Obj{"type": "output_text", "text": text, "annotations": []any{}}}))
		frames = append(frames, Obj{"type": "response.output_item.done", "sequence_number": len(frames), "output_index": 0, "item": item})
	}
	result := Obj{"id": id, "object": "response", "model": model, "created_at": time.Now().Unix(), "status": "completed", "output": out, "usage": Obj{"input_tokens": inputN, "output_tokens": outputN, "total_tokens": inputN + outputN}}
	return append(frames, Obj{"type": "response.completed", "sequence_number": len(frames), "response": result})
}
func field(p []byte, s string) string {
	k := []byte("\"" + s + "\":\"")
	ix := bytes.LastIndex(p, k)
	if ix < 0 {
		return ""
	}
	p = p[ix+len(k):]
	n := bytes.IndexByte(p, '"')
	if n < 0 || n > 120 {
		return ""
	}
	return string(p[:n])
}
func sniff(p []byte) (string, bool) {
	add("bytes", len(p))
	add("upstream", 1)
	thread := ""
	for i, b := range p {
		if b == 'T' && len(p)-i > 7 && p[i+6] == ':' && p[i+7] == ' ' && p[i+1] >= '0' && p[i+1] <= '9' {
			thread = string(p[i : i+6])
			break
		}
	}
	prev := field(p, "previous_response_id")
	if prev != "" {
		add("delta", 1)
		if thread != "" && !strings.Contains(prev, thread) {
			add("wrong_thread", 1)
		}
		if thread == "" && len(prev) > 11 {
			thread = prev[5:11]
		}
	}
	if thread == "" {
		add("missing_thread", 1)
	}
	cleanup := bytes.Contains(p, []byte(thread+": job0"))
	if cleanup {
		add("clean", 1)
		if prev != "" {
			add("clean_delta", 1)
		}
	}
	for _, m := range []string{"jpeg", "png", "webp", "jxl"} {
		n := bytes.Count(p, []byte("data:image/"+m+";base64,"))
		if n > 0 {
			add(m, n)
		}
	}
	return thread, cleanup
}
func socket(c *websocket.Conn, channel string) {
	defer c.Close()
	var write sync.Mutex
	var in atomic.Int64
	seen := map[string]bool{}
	add("opened", 1)
	for {
		_, b, e := c.ReadMessage()
		if e != nil {
			return
		}
		add("channel"+channel, 1)
		add("ws", 1)
		arrival := time.Now().UnixMicro()
		tag, wash := sniff(b)
		sid := field(b, "stream_id")
		if sid != "" {
			add("named", 1)
			seen[sid] = true
			notePeak("lanes", len(seen))
		}
		notePeak("parallel", int(in.Add(1)))
		go func() {
			defer in.Add(-1)
			n := seq.Add(1)
			time.Sleep(8 * time.Millisecond)
			replies := events(n, tag, wash, arrival)

			for _, item := range replies {
				if sid != "" {
					item["stream_id"] = sid
				}
				if item["type"] == "response.output_text.delta" {
					time.Sleep(pace)
					add("output_chunks", 1)
				}
				write.Lock()
				e := c.WriteJSON(item)
				write.Unlock()
				if e != nil {
					return
				}
			}
		}()
	}
}
func mock() {
	answer = string(read("requests/out"))
	up := websocket.Upgrader{ReadBufferSize: 16384, WriteBufferSize: 4096}
	http.HandleFunc("/stats", func(w http.ResponseWriter, r *http.Request) {
		mu.Lock()
		defer mu.Unlock()
		json.NewEncoder(w).Encode(counts)
		if r.Method == "POST" {
			counts = map[string]int{}
		}
	})
	http.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		ch := strings.Split(r.URL.Path, "/")[1]
		if websocket.IsWebSocketUpgrade(r) {
			c, e := up.Upgrade(w, r, nil)
			if e == nil {
				socket(c, ch)
			}
			return
		}
		b, e := io.ReadAll(r.Body)
		if e != nil {
			return
		}
		add("channel"+ch, 1)
		add("http", 1)
		arrival := time.Now().UnixMicro()
		tag, wash := sniff(b)
		n := seq.Add(1)
		time.Sleep(time.Millisecond * 8)
		w.Header().Set("Content-Type", "text/event-stream")
		for _, item := range events(n, tag, wash, arrival) {
			if item["type"] == "response.output_text.delta" {
				time.Sleep(pace)
				add("output_chunks", 1)
			}
			fmt.Fprintf(w, "event: %s\ndata: %s\n\n", item["type"], enc(item))
			w.(http.Flusher).Flush()
		}
	})
	panic(http.ListenAndServe("127.0.0.1:8182", nil))
}

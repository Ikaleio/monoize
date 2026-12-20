package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/gorilla/websocket"
)

const timeout = 14 * time.Second

type received struct {
	first int64
	id    string
	err   error
}
type frame struct {
	Type     string
	Stream   string `json:"stream_id"`
	Response struct {
		ID    string
		Error struct{ Code string }
	}
	Error struct{ Code string }
}

func finish(f frame, first int64) (received, bool) {
	switch f.Type {
	case "response.completed":
		if f.Response.ID == "" {
			return received{err: fmt.Errorf("missing id")}, true
		}
		return received{id: f.Response.ID, first: first}, true
	case "response.failed", "error", "response.incomplete":
		code := f.Error.Code
		if code == "" {
			code = f.Response.Error.Code
		}
		return received{err: fmt.Errorf("gateway %s", code)}, true
	}
	return received{}, false
}

func headers(i, session int) http.Header {
	h := http.Header{"Authorization": {auth(i)}, "Openai-Beta": {"responses_websockets=2026-02-06"}, "Session_id": {fmt.Sprintf("s%d-%d", epoch, session)}}
	if inbound(i) == "codex" {
		h.Set("User-Agent", "codex_cli_rs/0.1")
		h.Set("originator", "codex_cli_rs")
	}
	return h
}
func endpoint(ws bool, i int) string {
	base := "http://127.0.0.1:8181"
	if direct {
		base = "http://127.0.0.1:8182/direct"
	}
	if ws {
		base = "ws" + base[4:]
	}
	if inbound(i) == "codex" {
		return base + "/v1/codex/responses"
	}
	return base + "/v1/responses"
}

var httpClient = &http.Client{Transport: &http.Transport{MaxIdleConnsPerHost: 4096, MaxIdleConns: 4096, DisableCompression: true}, Timeout: timeout}

func post(i int, parts [][]byte) received {
	var length int64
	readers := make([]io.Reader, 0, len(parts))
	for _, p := range parts {
		readers = append(readers, bytes.NewReader(p))
		length += int64(len(p))
	}
	req, e := http.NewRequest("POST", endpoint(false, i), io.MultiReader(readers...))
	if e != nil {
		return received{err: e}
	}
	req.Header = headers(i, i)
	req.Header.Del("Openai-Beta")
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Accept", "text/event-stream")
	req.ContentLength = length
	r, e := httpClient.Do(req)
	if e != nil {
		return received{err: e}
	}
	defer r.Body.Close()
	if r.StatusCode != 200 {
		io.Copy(io.Discard, r.Body)
		return received{err: fmt.Errorf("http%d", r.StatusCode)}
	}
	s := bufio.NewScanner(r.Body)
	s.Buffer(make([]byte, 8192), 16<<20)
	var first int64
	for s.Scan() {
		b, ok := bytes.CutPrefix(s.Bytes(), []byte("data:"))
		if !ok {
			continue
		}
		if first == 0 {
			first = time.Now().UnixMicro()
		}
		var f frame
		if json.Unmarshal(b, &f) != nil {
			continue
		}
		if v, done := finish(f, first); done {
			io.Copy(io.Discard, r.Body)
			return v
		}
	}
	if err := s.Err(); err != nil {
		return received{err: err}
	}
	return received{err: io.ErrUnexpectedEOF}
}

func dial(i, session int) (*websocket.Conn, error) {
	d := websocket.Dialer{HandshakeTimeout: 5 * time.Second, WriteBufferSize: 32768}
	start := time.Now()
	c, r, e := d.Dial(endpoint(true, i), headers(i, session))
	record("handshake_us", int(time.Since(start).Microseconds()))
	if e == nil {
		return c, nil
	}
	code := "handshake"
	if r != nil {
		code += fmt.Sprint(r.StatusCode)
		r.Body.Close()
	}
	return nil, fmt.Errorf("%s", code)
}
func writeMessage(c *websocket.Conn, parts [][]byte, deadline time.Time) error {
	c.SetWriteDeadline(deadline)
	w, e := c.NextWriter(websocket.TextMessage)
	if e != nil {
		return e
	}
	for _, p := range parts {
		if _, e = w.Write(p); e != nil {
			return e
		}
	}
	return w.Close()
}
func exchange(c *websocket.Conn, parts [][]byte, start time.Time) received {
	if e := writeMessage(c, parts, start.Add(9*time.Second)); e != nil {
		return received{err: e}
	}
	c.SetReadDeadline(start.Add(timeout))
	var first int64
	for {
		_, r, e := c.NextReader()
		if e != nil {
			return received{err: e}
		}
		if first == 0 {
			first = time.Now().UnixMicro()
		}
		var f frame
		if e = json.NewDecoder(r).Decode(&f); e != nil {
			return received{err: e}
		}
		if v, done := finish(f, first); done {
			return v
		}
	}
}

// Multiplex only lanes belonging to the same client key. The single reader
// dispatches terminal events without blocking other lanes on a large writer.
type hub struct {
	c       *websocket.Conn
	free    chan struct{}
	closed  chan struct{}
	pending sync.Map
}
type waiter struct {
	first  int64
	result chan received
}

func (h *hub) readLoop() {
	defer close(h.closed)
	for {
		_, b, err := h.c.ReadMessage()
		if err != nil {
			return
		}
		at := time.Now().UnixMicro()
		var f frame
		if json.Unmarshal(b, &f) != nil {
			continue
		}
		raw, ok := h.pending.Load(f.Stream)
		if !ok {
			continue
		}
		w := raw.(*waiter)
		if w.first == 0 {
			w.first = at
		}
		if v, done := finish(f, w.first); done {
			select {
			case w.result <- v:
			default:
			}
		}
	}
}
func (h *hub) send(i int, parts [][]byte, start time.Time) received {
	ctx, cancel := context.WithDeadline(context.Background(), start.Add(timeout))
	defer cancel()
	sid := "s" + strconv.Itoa(i)
	w := &waiter{result: make(chan received, 1)}
	h.pending.Store(sid, w)
	defer h.pending.Delete(sid)
	select {
	case <-ctx.Done():
		return received{err: ctx.Err()}
	case <-h.closed:
		return received{err: io.ErrClosedPipe}
	case <-h.free:
	}
	record("mux_queue_us", int(time.Since(start).Microseconds()))
	err := writeMessage(h.c, parts, start.Add(9*time.Second))
	h.free <- struct{}{}
	if err != nil {
		return received{err: err}
	}
	select {
	case <-ctx.Done():
		return received{err: ctx.Err()}
	case <-h.closed:
		return received{err: io.ErrClosedPipe}
	case v := <-w.result:
		return v
	}
}
func group(i int) int { return i%64 + 64*(i/2048) }

type poolSlot struct {
	mu     sync.Mutex
	socket *hub
}

var pool sync.Map
var connects atomic.Int64

func getHub(i int) (*hub, error) {
	v, _ := pool.LoadOrStore(group(i), &poolSlot{})
	s := v.(*poolSlot)
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.socket != nil {
		select {
		case <-s.socket.closed:
			s.socket.c.Close()
		default:
			return s.socket, nil
		}
	}
	c, err := dial(i, group(i))
	if err != nil {
		return nil, err
	}
	h := &hub{c: c, free: make(chan struct{}, 1), closed: make(chan struct{})}
	h.free <- struct{}{}
	s.socket = h
	connects.Add(1)
	go h.readLoop()
	return h, nil
}

func prewarm(total int) {
	if layout != "exit" {
		return
	}
	seen := map[int]bool{}
	var wg sync.WaitGroup
	for i := 0; i < total; i++ {
		if inbound(i) == "mux" && !seen[group(i)] {
			seen[group(i)] = true
			wg.Add(1)
			go func() {
				defer wg.Done()
				if _, e := getHub(i); e != nil {
					record("warm_failed", 1)
				}
			}()
		}
	}
	wg.Wait()
}

func phases(id string, start, first int64) {
	fields := strings.Split(id, "_")
	if len(fields) < 5 {
		return
	}
	seen, _ := strconv.ParseInt(fields[len(fields)-2], 10, 64)
	write, _ := strconv.ParseInt(fields[len(fields)-1], 10, 64)
	if seen >= start && write >= seen && first >= write {
		record("to_mock_us", int(seen-start))
		record("at_mock_us", int(write-seen))
		record("from_mock_us", int(first-write))
	}
}

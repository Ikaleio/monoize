package main

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"math"
	"os"
	"strconv"
	"strings"
)

type Step struct {
	K                                   string
	S, N, Nodes, P, Tokens, Cached, Est int
	Delta                               bool
	Images                              []int
}

var paths = map[int][]Step{}
var clean [48][]byte
var answer string

func read(n string) []byte {
	b, e := os.ReadFile(n)
	if e != nil {
		panic(e)
	}
	return b
}
func prep() {
	if e := json.Unmarshal(read("paths.json"), &paths); e != nil {
		panic(e)
	}
	for i := range clean {
		clean[i] = read(fmt.Sprintf("requests/clean%d", i))
	}
}
func enc(v any) []byte {
	b, e := json.Marshal(v)
	if e != nil {
		panic(e)
	}
	return b
}
func auth(i int) string { return fmt.Sprintf("Bearer sk-local-synthetic-user-%04d-benchmark", i%64) }
func pct(a []int, p float64) int {
	if len(a) == 0 {
		return 0
	}
	return a[int(math.Ceil(float64(len(a))*p))-1]
}
func atoi(n string) int { n = strings.TrimSpace(n); x, _ := strconv.Atoi(n); return x }
func arg(i int) string {
	if len(os.Args) <= i {
		return ""
	}
	return os.Args[i]
}
func workload(i int) string {
	if i%4 == 1 {
		return "Clean"
	}
	if len(paths[i]) == 0 {
		panic(fmt.Sprintf("no trace for lane %d; prepare a larger bank", i))
	}
	return paths[i][0].K
}

// Keep agent sessions sticky. Rotate independent cleaning turns to smooth
// the requested traffic mix when the total is not divisible by five.
var layout = os.Getenv("REPLAY_LAYOUT")

// Allocate session ordinals independently of trace kind and of each other.
func bucket(i int) int { return ((i/4)*37 + (i%4)*23 + (i/400)*7) % 100 }
func inbound(i int) string {
	b := bucket(i) % 10
	switch layout {
	case "entry":
		if b < 3 {
			return "codex"
		}
		return "http"
	case "exit":
		if b < 9 {
			return "mux"
		}
		return "http"
	default:
		return "ws"
	}
}
func route(i, j, n int) int {
	b := bucket(i) / 10
	switch layout {
	case "entry":
		if b == 9 {
			return 7
		}
		return (i*5 + i/11) % 7
	case "exit":
		if b < 6 {
			return i / 4 % 4
		}
		return 4 + i/4%4
	}

	httpLane := i%5 == 1
	if n == 4 {
		httpLane = i == 1 && j%5 != 4
	}
	if i%4 == 1 && n >= 32 {
		httpLane = (i/4+j)%5 == 0
	}
	if httpLane {
		return 7
	}
	return (i/3 + i*3) % 7
}
func expand(b []byte, lane int, tag string) [][]byte {
	b = bytes.ReplaceAll(b, []byte("__RID__"), []byte(tag))
	var result [][]byte
	for {
		ix := bytes.Index(b, []byte("__FRAME_"))
		if ix < 0 {
			return append(result, b)
		}
		result = append(result, b[:ix])
		b = b[ix+8:]
		end := bytes.Index(b, []byte("__"))
		if end < 0 {
			panic("invalid frame reference")
		}
		id := lane*10000 + atoi(string(b[:end]))
		raw := read(fmt.Sprintf("variants/%d", id))
		prefix := "data:image/jpeg;base64,"
		if raw[0] != 255 {
			prefix = "data:image/png;base64,"
		}
		v := make([]byte, len(prefix), len(prefix)+base64.StdEncoding.EncodedLen(len(raw)))
		copy(v, prefix)
		v = base64.StdEncoding.AppendEncode(v, raw)
		result = append(result, v)
		b = b[end+2:]
	}
}
func payload(i, j, total int, k, prev string) ([][]byte, bool, Step) {
	tag := fmt.Sprintf("T%05d", i)
	start := fmt.Sprintf(`{"model":"gpt-5.4-%02d","stream":true,"store":false`, route(i, j, total))
	if inbound(i) != "http" {
		start += `,"type":"response.create"`
	}
	if inbound(i) == "mux" {
		start += fmt.Sprintf(`,"stream_id":"s%d"`, i)
	}
	if k == "Clean" {
		head := fmt.Sprintf("%s,\"input\":[{\"role\":\"user\",\"content\":[{\"type\":\"input_text\",\"text\":\"%s: job%05d ", start, tag, j)
		return [][]byte{[]byte(head), clean[(i/4*7+j)%len(clean)], []byte("\"}]}]}")}, false, Step{K: k, Tokens: 30000}
	}
	steps := paths[i]
	s := steps[j%len(steps)]
	suffix := "full"
	incremental := prev != "" && j%len(steps) > 0 && s.Delta && steps[(j-1)%len(steps)].N+1 == s.N
	if incremental {
		start += fmt.Sprintf(",\"previous_response_id\":%q", prev)
		suffix = "delta"
	}
	b := read(fmt.Sprintf("requests/%d_%d.%s", s.S, s.N, suffix))
	return append([][]byte{[]byte(start)}, expand(b, i, tag)...), incremental, s
}

// Brain adapter for any OpenAI-compatible chat endpoint with streaming.
// Covers DeepSeek on Google Vertex, OpenAI, Groq, Together, vLLM, Ollama, LM Studio and most others.
//
// Configure with environment variables:
//   OSD_BRAIN=vertex             uses `gcloud auth print-access-token` and OSD_GCP_PROJECT
//   OSD_BRAIN=openai-compatible  uses OSD_BASE_URL (ending in /v1) and OSD_API_KEY
//   OSD_MODEL                    model id, e.g. deepseek-ai/deepseek-v4.1-flash-maas
import { execSync } from 'node:child_process';

export function createBrain(env = process.env) {
  const kind = env.OSD_BRAIN || 'vertex';
  let url, headers;
  if (kind === 'vertex') {
    const project = env.OSD_GCP_PROJECT;
    if (!project) throw new Error('Set OSD_GCP_PROJECT for the vertex brain');
    const region = env.OSD_GCP_REGION || 'global';
    const host = region === 'global' ? 'aiplatform.googleapis.com' : `${region}-aiplatform.googleapis.com`;
    url = `https://${host}/v1/projects/${project}/locations/${region}/endpoints/openapi/chat/completions`;
    const token = execSync('gcloud auth print-access-token').toString().trim();
    headers = { Authorization: `Bearer ${token}`, 'x-goog-user-project': project };
  } else {
    if (!env.OSD_BASE_URL) throw new Error('Set OSD_BASE_URL for the openai-compatible brain');
    url = env.OSD_BASE_URL.replace(/\/$/, '') + '/chat/completions';
    headers = env.OSD_API_KEY ? { Authorization: `Bearer ${env.OSD_API_KEY}` } : {};
  }
  const model = env.OSD_MODEL || 'deepseek-ai/deepseek-v4.1-flash-maas';
  const stats = { calls: 0, tokensIn: 0, tokensOut: 0, model };

  // Yields text deltas as they stream in. Abort with the signal to cancel a stale generation.
  async function* stream(messages, signal) {
    stats.calls++;
    const res = await fetch(url, {
      method: 'POST', signal,
      headers: { ...headers, 'Content-Type': 'application/json' },
      body: JSON.stringify({ model, stream: true, max_tokens: 300, temperature: 0, stream_options: { include_usage: true }, messages }),
    });
    if (!res.ok) throw new Error(`brain HTTP ${res.status}: ${(await res.text()).slice(0, 200)}`);
    const dec = new TextDecoder(); let buf = '';
    for await (const chunk of res.body) {
      buf += dec.decode(chunk, { stream: true });
      let i;
      while ((i = buf.indexOf('\n')) >= 0) {
        const line = buf.slice(0, i).trim(); buf = buf.slice(i + 1);
        if (!line.startsWith('data:') || line.includes('[DONE]')) continue;
        const j = JSON.parse(line.slice(5));
        if (j.usage) { stats.tokensIn += j.usage.prompt_tokens || 0; stats.tokensOut += j.usage.completion_tokens || 0; }
        const d = j.choices?.[0]?.delta?.content;
        if (d) yield d;
      }
    }
  }
  return { stream, stats, kind, model };
}

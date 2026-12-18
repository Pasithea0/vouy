import { useState } from '@lynx-js/react';
import './App.css';

type TabId = 'home' | 'crew' | 'more';
type ConnectionMode = 'local' | 'tunnel' | 'hosted';

interface ChatMessage {
  id: string;
  role: 'user' | 'assistant';
  text: string;
}

interface ChatSummary {
  id: string;
  title: string;
  project: string;
}

const MORE_TILES = [
  { id: 'projects', title: 'Projects', sub: 'Remote repos' },
  { id: 'crew', title: 'Crew', sub: 'Team room' },
  { id: 'scheduled', title: 'Scheduled', sub: 'Tides & jobs' },
  { id: 'extensions', title: 'Extensions', sub: 'Desktop tools' },
  { id: 'voice', title: 'Voice', sub: 'Hands-free' },
  { id: 'customize', title: 'Customize', sub: 'Theme' },
  { id: 'connect', title: 'Connect', sub: 'QR & server' },
  { id: 'settings', title: 'Settings', sub: 'Host & prefs' },
];

function parsePairingPayload(raw: string): { url: string; token: string; mode: ConnectionMode } | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;

  if (trimmed.startsWith('{')) {
    try {
      const parsed = JSON.parse(trimmed) as { url?: string; serverUrl?: string; token?: string; passkey?: string; mode?: ConnectionMode };
      const url = (parsed.url || parsed.serverUrl || '').trim();
      if (!url) return null;
      return {
        url,
        token: (parsed.token || parsed.passkey || '').trim(),
        mode: parsed.mode || 'local',
      };
    } catch {
      return null;
    }
  }

  if (trimmed.startsWith('vouy://')) {
    const queryIndex = trimmed.indexOf('?');
    if (queryIndex === -1) return null;
    const params = new URLSearchParams(trimmed.slice(queryIndex + 1));
    const url = (params.get('url') || params.get('server') || '').trim();
    if (!url) return null;
    const modeParam = params.get('mode') as ConnectionMode | null;
    return {
      url,
      token: (params.get('token') || params.get('passkey') || '').trim(),
      mode: modeParam === 'tunnel' || modeParam === 'hosted' ? modeParam : 'local',
    };
  }

  if (trimmed.startsWith('http://') || trimmed.startsWith('https://')) {
    return { url: trimmed, token: '', mode: 'hosted' };
  }

  return null;
}

export function App() {
  const [dark, setDark] = useState(false);
  const [tab, setTab] = useState<TabId>('home');
  const [drawerOpen, setDrawerOpen] = useState(false);
  const [pairingOpen, setPairingOpen] = useState(false);

  const [mode, setMode] = useState<ConnectionMode>('local');
  const [serverUrl, setServerUrl] = useState('');
  const [token, setToken] = useState('');
  const [qrInput, setQrInput] = useState('');
  const [pairNotice, setPairNotice] = useState('');

  const [homeDraft, setHomeDraft] = useState('');
  const [crewDraft, setCrewDraft] = useState('');
  const [moreSearch, setMoreSearch] = useState('');

  const [chats, setChats] = useState<ChatSummary[]>([
    { id: 'c1', title: 'Desktop workspace check', project: 'vouy' },
  ]);
  const [activeChatId, setActiveChatId] = useState('c1');
  const [homeMessages, setHomeMessages] = useState<ChatMessage[]>([]);
  const [crewMessages, setCrewMessages] = useState<ChatMessage[]>([
    { id: 'crew-0', role: 'assistant', text: 'Crew is ready on your desktop workspace.' },
  ]);

  async function sendRemotePrompt(prompt: string, target: 'home' | 'crew') {
    const clean = prompt.trim();
    if (!clean) return;

    const userMsg: ChatMessage = { id: `u-${Date.now()}`, role: 'user', text: clean };
    if (target === 'home') {
      setHomeMessages((prev) => [...prev, userMsg]);
      setHomeDraft('');
    } else {
      setCrewMessages((prev) => [...prev, userMsg]);
      setCrewDraft('');
    }

    const base = serverUrl.trim().replace(/\/+$/, '');
    let reply = 'Connect to your desktop Vouy server in More -> Connect first.';

    if (base) {
      try {
        const res = await fetch(`${base}/api/task`, {
          method: 'POST',
          headers: {
            'Content-Type': 'application/json',
            ...(token ? { Authorization: `Bearer ${token}` } : {}),
          },
          body: JSON.stringify({
            prompt: target === 'crew' ? `[Crew] ${clean}` : clean,
          }),
        });
        const data = (await res.json()) as { reply?: string; error?: string };
        reply = data.reply || data.error || `HTTP ${res.status}`;
      } catch (err) {
        reply = err instanceof Error ? err.message : 'Unable to reach desktop Vouy server.';
      }
    }

    const assistantMsg: ChatMessage = { id: `a-${Date.now()}`, role: 'assistant', text: reply };
    if (target === 'home') {
      setHomeMessages((prev) => [...prev, assistantMsg]);
    } else {
      setCrewMessages((prev) => [...prev, assistantMsg]);
    }
  }

  function applyQr() {
    const parsed = parsePairingPayload(qrInput);
    if (!parsed) {
      setPairNotice('Paste a valid vouy://pair?url=...&token=... link or JSON.');
      return;
    }
    setMode(parsed.mode);
    setServerUrl(parsed.url);
    setToken(parsed.token);
    setPairNotice('QR payload applied. Tap Save & Connect.');
  }

  async function verifyConnection() {
    const base = serverUrl.trim().replace(/\/+$/, '');
    if (!base) {
      setPairNotice('Enter a Local, Tunnel, or Hosted server URL.');
      return;
    }
    try {
      const res = await fetch(`${base}/health`);
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      setPairNotice(`Connected via ${mode}.`);
      setPairingOpen(false);
    } catch (err) {
      setPairNotice(err instanceof Error ? err.message : 'Connection failed.');
    }
  }

  const visibleTiles = MORE_TILES.filter((t) => {
    const q = moreSearch.trim().toLowerCase();
    return !q || t.title.toLowerCase().includes(q) || t.sub.toLowerCase().includes(q);
  });

  return (
    <view className={dark ? 'vouy-root vouy-root--dark' : 'vouy-root'}>
      {tab === 'home' && <view className="sky-wash" />}

      {/* Top bar */}
      <view className="topbar">
        <view className="pill-btn" bindtap={() => setDrawerOpen(true)}>
          <text className="pill-btn-text">Menu</text>
        </view>
        {tab === 'crew' && <text className="card-title">Crew</text>}
        {tab === 'more' && <text className="card-title">More</text>}
        <view className="pill-btn" bindtap={() => setPairingOpen(true)}>
          <text className="pill-btn-text">Voice</text>
        </view>
      </view>

      {/* Screen body */}
      {tab === 'home' && (
        <>
          {homeMessages.length === 0 ? (
            <view className="greeting-wrap">
              <text className="greeting-title">Ready when you are</text>
              <text className="greeting-sub">
                {serverUrl ? `Connected (${mode})` : 'Pair with your desktop Vouy host'}
              </text>
              <view
                className="suggestion-card"
                bindtap={() =>
                  serverUrl
                    ? void sendRemotePrompt('Check current workspace status', 'home')
                    : setPairingOpen(true)
                }
              >
                <text className="card-title">
                  {serverUrl ? 'Check desktop workspace' : 'Connect to Vouy Desktop'}
                </text>
                <text className="card-sub">
                  {serverUrl ? 'Ask anything across your remote projects' : 'Scan QR or enter Local, Tunnel, or Hosted URL'}
                </text>
              </view>
            </view>
          ) : (
            <scroll-view className="stage-scroll" scroll-y>
              {homeMessages.map((m) => (
                <view key={m.id} className={`bubble-row bubble-row--${m.role}`}>
                  <view className={`bubble bubble--${m.role}`}>
                    <text className={`bubble-text--${m.role}`}>{m.text}</text>
                  </view>
                </view>
              ))}
            </scroll-view>
          )}

          <view className="composer-wrap">
            <view className="composer-pill">
              <view className="composer-circle" bindtap={() => setPairingOpen(true)}>
                <text className="pill-btn-text">+</text>
              </view>
              <input
                className="composer-input"
                placeholder="Ask anything"
                value={homeDraft}
                bindinput={(e: { detail: { value: string } }) => setHomeDraft(e.detail.value)}
              />
              <view className="composer-send" bindtap={() => void sendRemotePrompt(homeDraft, 'home')}>
                <text className="primary-pill-text">↑</text>
              </view>
            </view>
          </view>
        </>
      )}

      {tab === 'crew' && (
        <>
          <scroll-view className="stage-scroll" scroll-y>
            {crewMessages.map((m) => (
              <view key={m.id} className={`bubble-row bubble-row--${m.role}`}>
                <view className={`bubble bubble--${m.role}`}>
                  <text className={`bubble-text--${m.role}`}>{m.text}</text>
                </view>
              </view>
            ))}
          </scroll-view>

          <view className="composer-wrap">
            <view className="composer-pill">
              <input
                className="composer-input"
                placeholder="Message Crew"
                value={crewDraft}
                bindinput={(e: { detail: { value: string } }) => setCrewDraft(e.detail.value)}
              />
              <view className="composer-send" bindtap={() => void sendRemotePrompt(crewDraft, 'crew')}>
                <text className="primary-pill-text">↑</text>
              </view>
            </view>
          </view>
        </>
      )}

      {tab === 'more' && (
        <>
          <scroll-view className="stage-scroll" scroll-y>
            <view className="more-grid">
              {visibleTiles.map((tile) => (
                <view
                  key={tile.id}
                  className="more-tile"
                  bindtap={() => {
                    if (tile.id === 'crew') setTab('crew');
                    else if (tile.id === 'connect') setPairingOpen(true);
                    else if (tile.id === 'customize') setDark((v) => !v);
                  }}
                >
                  <text className="card-title">{tile.title}</text>
                  <text className="card-sub">{tile.sub}</text>
                </view>
              ))}
            </view>
          </scroll-view>

          <view className="composer-wrap">
            <view className="composer-pill">
              <input
                className="composer-input"
                placeholder="Search"
                value={moreSearch}
                bindinput={(e: { detail: { value: string } }) => setMoreSearch(e.detail.value)}
              />
            </view>
          </view>
        </>
      )}

      {/* Floating bottom tab bar */}
      <view className="floating-tabbar">
        {(['home', 'crew', 'more'] as TabId[]).map((item) => {
          const active = tab === item;
          const label = item === 'home' ? 'Home' : item === 'crew' ? 'Crew' : 'More';
          return (
            <view
              key={item}
              className={active ? 'tab-item tab-item--active' : 'tab-item'}
              bindtap={() => setTab(item)}
            >
              <text className={active ? 'tab-label tab-label--active' : 'tab-label'}>{label}</text>
            </view>
          );
        })}
      </view>

      {/* Slide-out Chats drawer */}
      {drawerOpen && (
        <view className="drawer-backdrop" bindtap={() => setDrawerOpen(false)}>
          <view className="drawer-panel" catchtap={() => {}}>
            {(['home', 'crew', 'more'] as TabId[]).map((item) => (
              <view
                key={item}
                className={tab === item ? 'drawer-nav-row drawer-nav-row--active' : 'drawer-nav-row'}
                bindtap={() => {
                  setTab(item);
                  setDrawerOpen(false);
                }}
              >
                <text className="card-title">{item === 'home' ? 'Home' : item === 'crew' ? 'Crew' : 'More'}</text>
              </view>
            ))}

            <text className="card-sub" style={{ marginTop: '14px', marginBottom: '8px' }}>Chats</text>
            <scroll-view style={{ flex: 1 }} scroll-y>
              {chats.map((c) => (
                <view
                  key={c.id}
                  className={c.id === activeChatId ? 'drawer-nav-row drawer-nav-row--active' : 'drawer-nav-row'}
                  bindtap={() => {
                    setActiveChatId(c.id);
                    setTab('home');
                    setDrawerOpen(false);
                  }}
                >
                  <text className="pill-btn-text">{c.title}</text>
                  <text className="card-sub">{c.project}</text>
                </view>
              ))}
            </scroll-view>

            <view
              className="primary-pill"
              bindtap={() => {
                const id = `c-${Date.now()}`;
                setChats((prev) => [{ id, title: 'New chat', project: 'vouy' }, ...prev]);
                setActiveChatId(id);
                setHomeMessages([]);
                setTab('home');
                setDrawerOpen(false);
              }}
            >
              <text className="primary-pill-text">+ New</text>
            </view>
          </view>
        </view>
      )}

      {/* QR Pairing & Connection Modal */}
      {pairingOpen && (
        <view className="modal-sheet">
          <view style={{ display: 'flex', flexDirection: 'row', justifyContent: 'space-between', alignItems: 'center' }}>
            <text className="card-title" style={{ fontSize: '20px' }}>Connect to Vouy</text>
            <view className="pill-btn" bindtap={() => setPairingOpen(false)}>
              <text className="pill-btn-text">Close</text>
            </view>
          </view>

          <text className="card-sub" style={{ marginTop: '6px' }}>
            Local Network, Tunnel, Hosted Instance, or QR payload
          </text>

          <input
            className="field-box"
            placeholder="Paste vouy://pair?url=...&token=... or JSON"
            value={qrInput}
            bindinput={(e: { detail: { value: string } }) => setQrInput(e.detail.value)}
          />
          <view className="pill-btn" style={{ marginTop: '8px' }} bindtap={applyQr}>
            <text className="pill-btn-text">Apply QR Payload</text>
          </view>

          <view style={{ display: 'flex', flexDirection: 'row', marginTop: '14px', gap: '8px' }}>
            {(['local', 'tunnel', 'hosted'] as ConnectionMode[]).map((m) => (
              <view
                key={m}
                className={mode === m ? 'tab-item tab-item--active' : 'tab-item'}
                style={{ backgroundColor: mode === m ? undefined : '#f4f4f4' }}
                bindtap={() => setMode(m)}
              >
                <text className={mode === m ? 'tab-label tab-label--active' : 'tab-label'}>
                  {m === 'local' ? 'Local' : m === 'tunnel' ? 'Tunnel' : 'Hosted'}
                </text>
              </view>
            ))}
          </view>

          <input
            className="field-box"
            placeholder="https://... or http://192.168.x.x:8787"
            value={serverUrl}
            bindinput={(e: { detail: { value: string } }) => setServerUrl(e.detail.value)}
          />
          <input
            className="field-box"
            placeholder="Bearer token or passkey"
            value={token}
            bindinput={(e: { detail: { value: string } }) => setToken(e.detail.value)}
          />

          {pairNotice ? <text className="card-sub" style={{ marginTop: '10px' }}>{pairNotice}</text> : null}

          <view className="primary-pill" bindtap={() => void verifyConnection()}>
            <text className="primary-pill-text">Save & Connect</text>
          </view>
        </view>
      )}
    </view>
  );
}

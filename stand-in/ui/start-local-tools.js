import '/ui/app.js';
import '/ui/guided.js';
import {mountFeel} from '/ui/feel-panel.js';
import { mountReplay } from '/ui/game-replay-panel.js';
import { mountTools221 } from '/ui/local-tools.js';
const bridge=globalThis[Symbol.for('standin.localtools221')];
mountReplay({getAvatar:bridge.current,token:bridge.token});
mountTools221(bridge);

mountFeel(bridge);

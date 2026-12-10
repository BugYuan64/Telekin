/** 浏览器入口，加载全局样式并将根应用挂载到 HTML 壳提供的节点。 */

import React from 'react';
import ReactDOM from 'react-dom/client';

import './styles/global.css';
import { App } from './App';

ReactDOM.createRoot(document.getElementById('root')!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);

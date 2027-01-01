// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

const js = document.getElementById('js'); js.textContent = 'ran (inlined as a module)'; js.className = 'ok';
const n = Number(localStorage.getItem('visits') || 0) + 1; localStorage.setItem('visits', String(n));
const ls = document.getElementById('ls'); ls.textContent = 'works (in memory), visits = ' + localStorage.getItem('visits'); ls.className = 'ok';

// Three.js 3D board view: geometry from the board description, LEDs driven
// by PWM duty, MCU heat glow from the thermal model, clickable button.

import * as THREE from "three";
import { OrbitControls } from "three/addons/controls/OrbitControls.js";
import { stimulus } from "../api";
import { store } from "../store";
import type { BoardConfig } from "../types";
import { potPositions } from "./board2d";
import { h } from "../util";

function labelTexture(lines: string[], w = 256, hgt = 128, bg = "#16191d", fg = "#e8eaed"): THREE.CanvasTexture {
  const c = document.createElement("canvas");
  c.width = w;
  c.height = hgt;
  const g = c.getContext("2d")!;
  g.fillStyle = bg;
  g.fillRect(0, 0, w, hgt);
  g.fillStyle = fg;
  g.textAlign = "center";
  g.textBaseline = "middle";
  lines.forEach((l, i) => {
    g.font = `${i === 0 ? 600 : 400} ${i === 0 ? 34 : 24}px ui-monospace, Menlo, monospace`;
    g.fillText(l, w / 2, hgt / 2 + (i - (lines.length - 1) / 2) * 38);
  });
  const t = new THREE.CanvasTexture(c);
  t.colorSpace = THREE.SRGBColorSpace;
  t.anisotropy = 4;
  return t;
}

function chipMesh(w: number, d: number, hgt: number, label: string[]): THREE.Group {
  const g = new THREE.Group();
  const body = new THREE.Mesh(new THREE.BoxGeometry(w, hgt, d), new THREE.MeshStandardMaterial({ color: 0x17191c, roughness: 0.55, metalness: 0.1 }));
  body.position.y = hgt / 2;
  body.castShadow = true;
  const top = new THREE.Mesh(new THREE.PlaneGeometry(w * 0.92, d * 0.92), new THREE.MeshBasicMaterial({ map: labelTexture(label, 256, Math.round((256 * d) / w)) }));
  top.rotation.x = -Math.PI / 2;
  top.position.y = hgt + 0.01;
  g.add(body, top);
  return g;
}

export function board3d(): { el: HTMLElement; setVisible: (v: boolean) => void } {
  const b: BoardConfig = store.board!;
  const { width_mm: W, height_mm: H } = b.layout;
  const wrap = h("div", { class: "board-wrap" });
  const renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true });
  renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
  renderer.shadowMap.enabled = true;
  renderer.shadowMap.type = THREE.PCFSoftShadowMap;
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  wrap.append(renderer.domElement);
  renderer.domElement.setAttribute("aria-label", `${b.board.name} 3D view`);

  const scene = new THREE.Scene();
  const camera = new THREE.PerspectiveCamera(38, 1, 1, 1000);
  camera.position.set(0, 72, 58);
  const controls = new OrbitControls(camera, renderer.domElement);
  controls.enableDamping = true;
  controls.maxPolarAngle = Math.PI * 0.48;
  controls.minDistance = 40;
  controls.maxDistance = 260;

  scene.add(new THREE.HemisphereLight(0xdfe8ff, 0x1a2a20, 0.9));
  const sun = new THREE.DirectionalLight(0xffffff, 1.6);
  sun.position.set(-40, 90, 50);
  sun.castShadow = true;
  sun.shadow.mapSize.set(1024, 1024);
  Object.assign(sun.shadow.camera, { left: -70, right: 70, top: 60, bottom: -60 });
  scene.add(sun);

  // Map board mm coordinates (origin top-left) to scene space centred on the board.
  const X = (x: number) => x - W / 2;
  const Z = (y: number) => y - H / 2;
  const PCB_T = 1.6;

  const pcb = new THREE.Mesh(new THREE.BoxGeometry(W, PCB_T, H), new THREE.MeshStandardMaterial({ color: b.layout.color, roughness: 0.65, metalness: 0.05 }));
  pcb.position.y = -PCB_T / 2;
  pcb.receiveShadow = true;
  scene.add(pcb);
  const holeMat = new THREE.MeshStandardMaterial({ color: 0xc9a227, metalness: 0.9, roughness: 0.3 });
  for (const [x, y] of [
    [3.5, 3.5],
    [W - 3.5, 3.5],
    [3.5, H - 3.5],
    [W - 3.5, H - 3.5],
  ]) {
    const ring = new THREE.Mesh(new THREE.RingGeometry(1.0, 1.7, 24), holeMat);
    ring.rotation.x = -Math.PI / 2;
    ring.position.set(X(x), 0.02, Z(y));
    scene.add(ring);
  }

  // Copper traces from the MCU to every part.
  const traceMat = new THREE.MeshStandardMaterial({ color: 0xc9a227, metalness: 0.85, roughness: 0.35 });
  const [mx, my] = b.layout.mcu_at;
  const segment = (x1: number, z1: number, x2: number, z2: number) => {
    const len = Math.hypot(x2 - x1, z2 - z1);
    if (len < 0.01) return;
    const m = new THREE.Mesh(new THREE.BoxGeometry(len, 0.05, 0.45), traceMat);
    m.position.set(X((x1 + x2) / 2), 0.03, Z((z1 + z2) / 2));
    m.rotation.y = -Math.atan2(z2 - z1, x2 - x1);
    scene.add(m);
  };
  const route = (p: [number, number]) => {
    const half = b.layout.mcu_size_mm / 2 + 1.2;
    const dx = p[0] - mx;
    const dy = p[1] - my;
    if (Math.abs(dx) > Math.abs(dy)) {
      const ex = mx + Math.sign(dx) * half;
      const ey = my + Math.max(-half + 1, Math.min(half - 1, dy * 0.35));
      const midx = (ex + p[0]) / 2;
      segment(ex, ey, midx, ey);
      segment(midx, ey, midx, p[1]);
      segment(midx, p[1], p[0], p[1]);
    } else {
      const ey = my + Math.sign(dy) * half;
      const ex = mx + Math.max(-half + 1, Math.min(half - 1, dx * 0.35));
      const midy = (ey + p[1]) / 2;
      segment(ex, ey, ex, midy);
      segment(ex, midy, p[0], midy);
      segment(p[0], midy, p[0], p[1]);
    }
  };
  [...b.leds, ...b.buttons, ...b.pots, ...b.consoles, ...b.spi_devices, ...b.i2c_devices].forEach((p) => route(p.at));

  // MCU with gull-wing pins and heat glow.
  const ms = b.layout.mcu_size_mm;
  const mcu = chipMesh(ms, ms, 1.4, ["STM32", b.board.mcu.replace("STM32", "")]);
  mcu.position.set(X(mx), 0, Z(my));
  const mcuBody = mcu.children[0] as THREE.Mesh<THREE.BoxGeometry, THREE.MeshStandardMaterial>;
  scene.add(mcu);
  const pinGeom = new THREE.BoxGeometry(0.25, 0.25, 1.1);
  const pinMat = new THREE.MeshStandardMaterial({ color: 0xc8ccd2, metalness: 0.9, roughness: 0.25 });
  const pins = new THREE.InstancedMesh(pinGeom, pinMat, 100);
  const tmp = new THREE.Object3D();
  let n = 0;
  for (let side = 0; side < 4; side++) {
    for (let i = 0; i < 25; i++) {
      const o = -ms / 2 + 0.9 + i * ((ms - 1.8) / 24);
      const d = ms / 2 + 0.5;
      const [px, pz, rot] = side === 0 ? [o, -d, 0] : side === 1 ? [o, d, 0] : side === 2 ? [-d, o, Math.PI / 2] : [d, o, Math.PI / 2];
      tmp.position.set(X(mx) + px, 0.15, Z(my) + pz);
      tmp.rotation.set(0, rot, 0);
      tmp.updateMatrix();
      pins.setMatrixAt(n++, tmp.matrix);
    }
  }
  scene.add(pins);

  // LEDs: emissive lens + point light.
  const leds = b.leds.map((l) => {
    const color = new THREE.Color(l.color);
    const mat = new THREE.MeshStandardMaterial({ color: color.clone().multiplyScalar(0.35), emissive: color, emissiveIntensity: 0, roughness: 0.25, transparent: true, opacity: 0.92 });
    const lens = new THREE.Mesh(new THREE.BoxGeometry(3.2, 1.1, 2), mat);
    lens.position.set(X(l.at[0]), 0.55, Z(l.at[1]));
    lens.castShadow = true;
    const light = new THREE.PointLight(color, 0, 28, 1.6);
    light.position.set(X(l.at[0]), 3, Z(l.at[1]));
    scene.add(lens, light);
    return { mat, light };
  });

  // Buttons (raycast target) and potentiometers.
  const buttonCaps: THREE.Mesh[] = [];
  b.buttons.forEach((cfg) => {
    const base = new THREE.Mesh(new THREE.BoxGeometry(6, 1.6, 6), new THREE.MeshStandardMaterial({ color: 0x2b2f36, roughness: 0.6 }));
    base.position.set(X(cfg.at[0]), 0.8, Z(cfg.at[1]));
    const cap = new THREE.Mesh(new THREE.CylinderGeometry(2.1, 2.1, 1.4, 32), new THREE.MeshStandardMaterial({ color: 0x1f6feb, roughness: 0.4 }));
    cap.position.set(X(cfg.at[0]), 2.2, Z(cfg.at[1]));
    cap.userData.id = cfg.id;
    cap.castShadow = true;
    buttonCaps.push(cap);
    scene.add(base, cap);
  });
  const knobs = b.pots.map((cfg) => {
    const body = new THREE.Mesh(new THREE.CylinderGeometry(3.4, 3.4, 2.2, 40), new THREE.MeshStandardMaterial({ color: 0x3a3f47, roughness: 0.5 }));
    body.position.set(X(cfg.at[0]), 1.1, Z(cfg.at[1]));
    const knob = new THREE.Group();
    const k = new THREE.Mesh(new THREE.CylinderGeometry(1.9, 2.2, 2.6, 24), new THREE.MeshStandardMaterial({ color: 0x9aa1ab, metalness: 0.6, roughness: 0.3 }));
    const mark = new THREE.Mesh(new THREE.BoxGeometry(0.5, 0.1, 1.6), new THREE.MeshBasicMaterial({ color: 0xffffff }));
    mark.position.set(0, 1.32, -0.9);
    knob.add(k, mark);
    knob.position.set(X(cfg.at[0]), 3.4, Z(cfg.at[1]));
    scene.add(body, knob);
    return { knob, id: cfg.id };
  });

  for (const d of b.spi_devices) {
    const c = chipMesh(10, 5.2, 1.0, [d.id, d.kind.toUpperCase()]);
    c.position.set(X(d.at[0]), 0, Z(d.at[1]));
    scene.add(c);
  }
  for (const d of b.i2c_devices) {
    const c = chipMesh(10, 5.2, 1.0, [d.id, d.kind.toUpperCase()]);
    c.position.set(X(d.at[0]), 0, Z(d.at[1]));
    scene.add(c);
  }
  for (const c of b.consoles) {
    const hdr = new THREE.Mesh(new THREE.BoxGeometry(10, 2.5, 4), new THREE.MeshStandardMaterial({ color: 0x111111, roughness: 0.7 }));
    hdr.position.set(X(c.at[0]), 1.25, Z(c.at[1]));
    scene.add(hdr);
    for (let i = 0; i < 4; i++) {
      const pin = new THREE.Mesh(new THREE.BoxGeometry(0.64, 6, 0.64), holeMat);
      pin.position.set(X(c.at[0]) - 3.6 + i * 2.4, 3, Z(c.at[1]));
      scene.add(pin);
    }
  }

  // Interaction: press a button by clicking its cap.
  const ray = new THREE.Raycaster();
  const pointer = new THREE.Vector2();
  let pressed: string | null = null;
  renderer.domElement.addEventListener("pointerdown", (e) => {
    const r = renderer.domElement.getBoundingClientRect();
    pointer.set(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1);
    ray.setFromCamera(pointer, camera);
    const hit = ray.intersectObjects(buttonCaps)[0];
    if (hit) {
      pressed = hit.object.userData.id as string;
      controls.enabled = false;
      stimulus({ type: "button", id: pressed, pressed: true });
    }
  });
  const release = () => {
    if (pressed) stimulus({ type: "button", id: pressed, pressed: false });
    pressed = null;
    controls.enabled = true;
  };
  renderer.domElement.addEventListener("pointerup", release);
  renderer.domElement.addEventListener("pointerleave", release);

  let visible = false;
  const resize = () => {
    const w = wrap.clientWidth;
    const hh = wrap.clientHeight;
    if (!w || !hh) return;
    renderer.setSize(w, hh, false);
    camera.aspect = w / hh;
    camera.updateProjectionMatrix();
  };
  new ResizeObserver(resize).observe(wrap);

  const heatColor = new THREE.Color();
  const loop = () => {
    if (!visible) return;
    requestAnimationFrame(loop);
    const t = store.t;
    if (t) {
      leds.forEach((l, i) => {
        const d = t.ledDuty[i] ?? 0;
        l.mat.emissiveIntensity = 0.05 + 2.4 * d;
        l.light.intensity = 260 * d;
      });
      buttonCaps.forEach((c, i) => {
        const on = t.buttons[i] === 1;
        c.position.y = on ? 1.75 : 2.2;
        (c.material as THREE.MeshStandardMaterial).color.set(on ? 0xf5a524 : 0x1f6feb);
      });
      const rise = Math.max(0, Math.min(1, (t.junctionC - 30) / 50));
      heatColor.setRGB(rise, rise * 0.25, 0);
      mcuBody.material.emissive.copy(heatColor);
      mcuBody.material.emissiveIntensity = rise * 1.5;
    }
    knobs.forEach((k) => {
      const pos = potPositions.get(k.id) ?? 0.5;
      k.knob.rotation.y = -((-135 + 270 * pos) * Math.PI) / 180;
    });
    controls.update();
    renderer.render(scene, camera);
  };

  return {
    el: wrap,
    setVisible(v) {
      const was = visible;
      visible = v;
      if (v && !was) {
        resize();
        requestAnimationFrame(loop);
      }
    },
  };
}

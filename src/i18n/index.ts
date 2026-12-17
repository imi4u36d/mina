// SPDX-License-Identifier: MIT
// Copyright (c) 2026 wangzhuo

import i18n from "i18next";
import { initReactI18next } from "react-i18next";

import appEn from "./locales/en/app";
import commonEn from "./locales/en/common";
import chatEn from "./locales/en/chat";
import modelsEn from "./locales/en/models";
import paletteEn from "./locales/en/palette";
import providersEn from "./locales/en/providers";
import profilesEn from "./locales/en/profiles";
import resourcesEn from "./locales/en/resources";
import settingsEn from "./locales/en/settings";
import appZh from "./locales/zh/app";
import commonZh from "./locales/zh/common";
import chatZh from "./locales/zh/chat";
import modelsZh from "./locales/zh/models";
import paletteZh from "./locales/zh/palette";
import providersZh from "./locales/zh/providers";
import profilesZh from "./locales/zh/profiles";
import resourcesZh from "./locales/zh/resources";
import settingsZh from "./locales/zh/settings";

export const LANGUAGES = [
  { id: "zh", label: "中文" },
  { id: "en", label: "English" },
] as const;

export type LanguageId = (typeof LANGUAGES)[number]["id"];

const STORAGE_KEY = "mina.language";

function storedLanguage(): LanguageId {
  try {
    const value = localStorage.getItem(STORAGE_KEY);
    if (value === "zh" || value === "en") return value;
  } catch {
    // localStorage can throw in restricted contexts; fall back to Chinese.
  }
  return "zh";
}

void i18n.use(initReactI18next).init({
  resources: {
    zh: {
      translation: {
        app: appZh,
        common: commonZh,
        palette: paletteZh,
        chat: chatZh,
        models: modelsZh,
        settings: settingsZh,
        profiles: profilesZh,
        resources: resourcesZh,
      },
      providers: providersZh,
    },
    en: {
      translation: {
        app: appEn,
        common: commonEn,
        palette: paletteEn,
        chat: chatEn,
        models: modelsEn,
        settings: settingsEn,
        profiles: profilesEn,
        resources: resourcesEn,
      },
      providers: providersEn,
    },
  },
  lng: storedLanguage(),
  fallbackLng: "zh",
  interpolation: { escapeValue: false },
});

export function currentLanguage(): LanguageId {
  return i18n.language === "en" ? "en" : "zh";
}

export function changeLanguage(lang: LanguageId) {
  void i18n.changeLanguage(lang);
  try {
    localStorage.setItem(STORAGE_KEY, lang);
  } catch {
    // Persistence is best-effort; the in-memory language still switches.
  }
}

export default i18n;

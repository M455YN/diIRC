import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Zap } from "lucide-react";
import { Button } from "@/components/ui/button";
import { switchToNative } from "@/lib/handover";

export function useNativeStart() {
  const { t } = useTranslation();
  const [starting, setStarting] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const start = async () => {
    setStarting(true);
    setError(null);
    try {
      await switchToNative();
    } catch (e) {
      const reason = e instanceof Error ? e.message : String(e);
      setError(reason === "not_found" ? t("settings.native.notFound") : t("settings.native.failed", { error: reason }));
      setStarting(false);
    }
  };

  return { start, starting, error };
}

export const NativeSection = () => {
  const { t } = useTranslation();
  const { start, starting, error } = useNativeStart();

  return (
    <div className="rounded-xl border border-zinc-200 dark:border-zinc-700/60 bg-zinc-50 dark:bg-[#2b2d31] p-4 shadow-sm space-y-3">
      <p className="text-xs text-zinc-500 dark:text-zinc-400 leading-relaxed">{t("settings.native.description")}</p>
      <Button size="sm" disabled={starting} onClick={start} className="text-xs font-semibold gap-x-1.5">
        <Zap className="w-3.5 h-3.5" />
        {starting ? t("settings.native.starting") : t("settings.native.run")}
      </Button>
      {error && <p role="alert" className="text-xs text-rose-500">{error}</p>}
    </div>
  );
};

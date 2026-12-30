import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Zap } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";
import { useNativeStart } from "@/components/settings/native-section";
import { declineNative, offersNative } from "@/lib/handover";

/** Measured in version 0.3.5-20, 2.5 minutes after the start, with all processes of the built-in browser. */
const MEMORY = [
  { version: "current", mb: 130, color: "bg-zinc-400 dark:bg-zinc-500" },
  { version: "native", mb: 13, color: "bg-emerald-500" },
];

/** Asks once whether to change to the native client. Not in the modal store, where the next window would replace it. */
export const NativeOffer = () => {
  const { t } = useTranslation();
  const [open, setOpen] = useState(offersNative);
  const { start, starting, error } = useNativeStart();

  const stay = () => {
    if (starting) return;
    declineNative();
    setOpen(false);
  };

  return (
    <Dialog open={open} onOpenChange={stay}>
      <DialogContent className="bg-white dark:bg-[#313338] text-zinc-900 dark:text-zinc-100 p-0 overflow-hidden sm:max-w-lg border border-zinc-200 dark:border-zinc-800 shadow-2xl rounded-xl">
        <DialogHeader className="pt-6 px-6 space-y-2">
          <div className="mx-auto w-12 h-12 rounded-2xl bg-indigo-500/10 border border-indigo-500/20 flex items-center justify-center text-indigo-500 mb-1">
            <Zap className="w-6 h-6" />
          </div>
          <DialogTitle className="text-xl text-center font-bold">{t("nativeOffer.title")}</DialogTitle>
          <DialogDescription className="text-center text-sm text-zinc-500 dark:text-zinc-400">{t("nativeOffer.description")}</DialogDescription>
        </DialogHeader>
        <div className="px-6 py-2 space-y-4 text-sm text-zinc-700 dark:text-zinc-300">
          <div className="space-y-2">
            <p className="text-xs font-semibold">{t("nativeOffer.memory")}</p>
            {MEMORY.map(({ version, mb, color }) => (
              <div key={version} className="grid grid-cols-[7rem_1fr_5.5rem] items-center gap-x-3">
                <span>{t(`nativeOffer.${version}`)}</span>
                <div className="h-2 rounded-full bg-zinc-200 dark:bg-zinc-700/60">
                  <div className={`h-full rounded-full ${color}`} style={{ width: `${(100 * mb) / MEMORY[0].mb}%` }} />
                </div>
                <span className="text-right font-semibold tabular-nums">{t("nativeOffer.mb", { mb })}</span>
              </div>
            ))}
            <p className="text-xs text-zinc-500 dark:text-zinc-400">{t("nativeOffer.measured")}</p>
          </div>
          <p>{t("nativeOffer.data")}</p>
        </div>
        {error && <p role="alert" className="px-6 text-xs text-rose-500 break-words">{error}</p>}
        <div className="p-4 mt-2 bg-zinc-100 dark:bg-[#2b2d31] flex items-center justify-end gap-x-2 border-t border-zinc-200 dark:border-zinc-800">
          <Button variant="outline" size="sm" disabled={starting} onClick={stay} className="text-xs border-zinc-300 dark:border-zinc-700 text-zinc-700 dark:text-zinc-300">
            {t("nativeOffer.stay")}
          </Button>
          <Button size="sm" disabled={starting} onClick={start} className="text-xs font-bold bg-indigo-600 text-white hover:bg-indigo-700">
            {starting ? t("settings.native.starting") : t("nativeOffer.go")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
};

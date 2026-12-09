class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.87"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.87/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "1d8e8fff96272b915fac4c4b4d6343e5a53a292d13dfc5fb973808bd9674e7af"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.87/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "99dd43412a2fd2bfc0ea4236f226f6ff26d45eae285c4b9942c4fbd5751996ce"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.87/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "81fce9f128bc8c02ed47e6781f38701f29a08a28baf6d4d3b18ee80181ebb17c"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.87/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "ed8144fa83084645d8de01a1f8e31e6de9b77949e61176f2bf9210c61993d5f7"
    end
  end

  def install
    bin.install "barkcli"
  end

  test do
    system "#{bin}/barkcli", "--version"
  end

  livecheck do
    url :stable
    regex(/^v?(d+(?:.d+)+)$/i)
  end
end

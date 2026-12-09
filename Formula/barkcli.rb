class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.86"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.86/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "eea93ef9a0ffd3097715a72b654f07d827ca41f0f2d77a491bec022b32df13c8"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.86/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "ed842922ff8746e5cf7bfd7bc8c3c0ab1910e9d5d2993f2982c69ed6907db017"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.86/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "ceef5b97b5bf6ebee5527f43b98e91f9d813651ae5910c0a407e44af0949c813"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.86/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "b52a4240873154b203fae25194b3535ccea4a703d9432ddad728de22189002cb"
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

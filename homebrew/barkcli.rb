class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.98"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.98/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "fb7a0682c1547afe67c0282c0a98a76cd760d0ed69786493dacd6f07d1d2b79a"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.98/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "9d5d317b1d2f23bd7a15629f40d436d78cd22d1bdd41c7cd1b1bd1688ad9007e"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.98/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "6036fdea70a4984ed268c4130592cf963d0bae196a3b47935f4c29a5057bace3"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.98/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "5b9157f18f34384a2b627c4df9c3fbf2b7452219d5e739caf49ce025cb064490"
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

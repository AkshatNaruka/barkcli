class Barkcli < Formula
  desc "The management layer for AI agents — intent, plans, worktrees, test gate, merge train"
  homepage "https://github.com/AkshatNaruka/barkcli"
  version "0.4.89"
  license "MIT"

  on_macos do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.89/barkcli-aarch64-apple-darwin.tar.gz"
      sha256 "e626ac6b5298844febdd42f2a58d773ce460ec1b44112bf55ef610745f95ff12"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.89/barkcli-x86_64-apple-darwin.tar.gz"
      sha256 "0675d5f2ef2bb4afae44d221db34933d23b897e88a8789bdda0352275d970806"
    end
  end

  on_linux do
    if Hardware::CPU.arm?
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.89/barkcli-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "85dcc3ec62f0281a9c2ca254dece2da5a702b7ef04b718f732092a84a31285e2"
    else
      url "https://github.com/AkshatNaruka/barkcli/releases/download/v0.4.89/barkcli-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "556f5a5cca637056d2bfafe148c91b00fb126e139566c6816dda9a5247b55d27"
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

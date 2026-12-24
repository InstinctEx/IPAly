// Minimal QA fixture for Apple's iOS-on-Mac runtime. These are declarations of
// public Objective-C interfaces used by the sample, independent of SDK headers.
typedef struct { double x, y; } Point;
typedef struct { double width, height; } Size;
typedef struct { Point origin; Size size; } Rect;
typedef long Integer;
@class NSString;
@interface NSObject
+ (instancetype)alloc;
+ (instancetype)new;
@end
@interface UIResponder : NSObject @end
@interface UIColor : NSObject
+ (UIColor *)systemBackgroundColor;
+ (UIColor *)labelColor;
@end
@interface UIView : UIResponder
@property Rect frame;
@property(readonly) Rect bounds;
@property(strong) UIColor *backgroundColor;
- (void)addSubview:(UIView *)view;
@end
@interface UILabel : UIView
@property(copy) NSString *text;
@property(strong) UIColor *textColor;
@property Integer textAlignment;
@property Integer numberOfLines;
@end
@interface UIViewController : UIResponder
@property(readonly) UIView *view;
- (void)viewDidLoad;
- (void)viewDidLayoutSubviews;
@end
@interface UIWindow : UIView
- (instancetype)initWithWindowScene:(id)scene;
@property(strong) UIViewController *rootViewController;
- (void)makeKeyAndVisible;
@end
extern int UIApplicationMain(int, char **, NSString *, NSString *);

@interface PreviewController : UIViewController
@property(strong) UILabel *label;
@end
@implementation PreviewController
- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = [UIColor systemBackgroundColor];
    self.label = [UILabel new];
    self.label.text = @"IPAly\nPreview launched successfully.";
    self.label.textColor = [UIColor labelColor];
    self.label.textAlignment = 1;
    self.label.numberOfLines = 0;
    [self.view addSubview:self.label];
}
- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    self.label.frame = self.view.bounds;
}
@end
@protocol UISceneDelegate @end
@protocol UIWindowSceneDelegate <UISceneDelegate> @end
@interface PreviewScene : UIResponder <UIWindowSceneDelegate>
@property(strong) UIWindow *window;
@end
@implementation PreviewScene
- (void)scene:(id)scene willConnectToSession:(id)session options:(id)options {
    self.window = [[UIWindow alloc] initWithWindowScene:scene];
    self.window.rootViewController = [PreviewController new];
    [self.window makeKeyAndVisible];
}
@end
@protocol UIApplicationDelegate @end
@interface PreviewDelegate : UIResponder <UIApplicationDelegate> @end
@implementation PreviewDelegate @end
int main(int argc, char **argv) {
    @autoreleasepool { return UIApplicationMain(argc, argv, (void *)0, @"PreviewDelegate"); }
}
